//! Orchestration of operations: everything that posts a journal entry goes through a
//! [`PostingContext`].
//!
//! Every operation follows the same order: validate the request → [`PostingContext::begin`]
//! (which claims the idempotency key, if the request has one, before any other lock, then reads
//! the settings and, on PostgreSQL, holds them for the rest of the transaction) →
//! read and lock what it needs, in the lock order of [`StoreTx`] → compute everything with
//! `gridflow-core`, adding lines to one [`EntryBuilder`] → [`PostingContext::record`] → write
//! the kind-specific rows (layers, serial items, open items, settlements, and money movements
//! through [`PostingContext::write_money_movements`]), which reference the operation →
//! [`PostingContext::finish`], which stores the key, commits and returns the operation's
//! [`Warning`]s. Any error before the commit drops the transaction, so nothing is written. Two transactions start with
//! [`PostingContext::begin_locked`] instead: the period close of [`close`], which changes the
//! settings, and the [`opening`] balance, which must run alone so that it is never recorded
//! together with another opening or after another operation.

use std::sync::Arc;

use chrono::{NaiveDate, Utc};
use gridflow_core::{
    Currency, EntryBuilder, ExchangeRate, JournalEntry, Money, TaxLine, TaxTreatment, convert,
};
use gridflow_store::{
    BusinessSettings, MoneyMovement, Operation, OperationDetail, OperationKind, OperationLine,
    OperationStatus, Store, StoreTx,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::idempotency::Answer;

pub mod adjustment;
pub mod asset;
pub mod cancel;
pub mod close;
pub mod cost_correction;
pub mod discount;
pub mod document;
pub mod expense;
pub mod fx_check;
pub mod idempotency;
pub mod money;
pub mod opening;
pub mod production;
pub mod purchase;
pub mod recipe;
pub mod returns;
pub mod sale;
pub mod settlement;
pub mod stock;
pub mod warning;

pub use idempotency::{Actor, IdempotencyKey, replay, replay_disposal};
pub use warning::Warning;

/// How a document is settled: left owing, or paid at once from a money account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PaymentTerms {
    /// Left owing as an open item, optionally with a due date on or after the document date.
    Credit {
        #[serde(skip_serializing_if = "Option::is_none")]
        due_date: Option<NaiveDate>,
    },
    /// Paid in full from `money_account_id`, an account in the document currency or the base
    /// currency. `amount` is in the account's currency: it defaults to the document total when
    /// the account is in the document currency and is required otherwise.
    Cash {
        money_account_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        amount: Option<i64>,
    },
}

/// One line's money in the document currency and in the base currency, all in minor units.
///
/// `subtotal + tax == total`. The base amounts are converted line by line, never from a total
/// (no phantom cents), so a document's base total is the sum of its lines'
/// `subtotal_base + tax_base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineMoney {
    pub subtotal: i64,
    pub tax: i64,
    pub total: i64,
    pub subtotal_base: i64,
    pub tax_base: i64,
}

impl LineMoney {
    /// `subtotal_base + tax_base`.
    pub fn total_base(&self) -> Result<i64, ApiError> {
        checked_sum([self.subtotal_base, self.tax_base])
    }
}

/// Adds amounts, failing with `422 amount out of range` instead of overflowing.
pub fn checked_sum(amounts: impl IntoIterator<Item = i64>) -> Result<i64, ApiError> {
    amounts
        .into_iter()
        .try_fold(0_i64, i64::checked_add)
        .ok_or_else(|| gridflow_core::CoreError::Overflow.into())
}

/// A recorded operation read back after the commit, and the warnings it raised.
pub type Posted = (OperationDetail, Vec<Warning>);

/// The open write transaction of one operation, with what every operation needs to know.
pub struct PostingContext {
    pub tx: Box<dyn StoreTx>,
    /// Read with [`StoreTx::settings_for_posting`], or with [`StoreTx::lock_settings`] for a
    /// [`PostingContext::begin_locked`] context: on PostgreSQL a period close waits until a
    /// posting transaction ends, and a posting that starts after a close waits for it.
    pub settings: BusinessSettings,
    /// The depreciation operations a disposal posted before its own, which a retry must name too.
    pub depreciation_ids: Vec<Uuid>,
    /// Who records the operation, and the key to store with it.
    actor: Actor,
    store: Arc<dyn Store>,
    opening_date: Option<NaiveDate>,
    /// Collected with [`PostingContext::warn`] and returned by [`PostingContext::finish`].
    warnings: Vec<Warning>,
    /// The money accounts that received a negative movement, in the order they first did.
    debited: Vec<Uuid>,
}

impl PostingContext {
    /// Begins the transaction, claims the actor's idempotency key as its first lock, and reads
    /// the settings and the date of the active opening, if any. A key already used ends here:
    /// see [`idempotency`]. Before calling it, check only what the request alone decides: a
    /// check of the current state could refuse the retry of a recorded request.
    ///
    /// Before setup the settings do not exist: `409 not_initialized`.
    pub async fn begin(store: &Arc<dyn Store>, actor: Actor) -> Result<Self, ApiError> {
        let mut tx = idempotency::begin(store, &actor).await?;
        let settings = tx.settings_for_posting().await;
        Self::with_settings(store, tx, settings, actor).await
    }

    /// Like [`PostingContext::begin`], but takes the settings locked for change
    /// ([`StoreTx::lock_settings`]), as a period close and an opening balance do: on PostgreSQL
    /// it waits for every posting that holds the settings and blocks every later one until it
    /// ends. The settings it holds, `closed_through` included, are the ones nobody can change
    /// before this transaction ends.
    ///
    /// The settings lock must be the first one taken after the key. A transaction that read the
    /// settings with [`PostingContext::begin`] and then locked them for change would deadlock with
    /// another doing the same, so a transaction that changes the settings never starts with
    /// `begin`.
    pub async fn begin_locked(store: &Arc<dyn Store>, actor: Actor) -> Result<Self, ApiError> {
        let mut tx = idempotency::begin(store, &actor).await?;
        let settings = tx.lock_settings().await;
        Self::with_settings(store, tx, settings, actor).await
    }

    async fn with_settings(
        store: &Arc<dyn Store>,
        mut tx: Box<dyn StoreTx>,
        settings: Result<BusinessSettings, gridflow_store::StoreError>,
        actor: Actor,
    ) -> Result<Self, ApiError> {
        let settings = match settings {
            Err(gridflow_store::StoreError::NotFound) => return Err(ApiError::NotInitialized),
            other => other?,
        };
        let opening_date = tx.active_opening().await?.map(|opening| opening.date);
        Ok(PostingContext {
            tx,
            settings,
            depreciation_ids: Vec::new(),
            actor,
            store: Arc::clone(store),
            opening_date,
            warnings: Vec::new(),
            debited: Vec::new(),
        })
    }

    /// The date of the active opening balance, if there is one.
    pub fn opening_date(&self) -> Option<NaiveDate> {
        self.opening_date
    }

    /// The business's base currency.
    pub fn base(&self) -> Currency {
        self.settings.base_currency
    }

    /// An operation may be dated after the last closed period (`409 period_closed`) and not
    /// before the active opening (`422`).
    pub fn check_date(&self, date: NaiveDate) -> Result<(), ApiError> {
        if self
            .settings
            .closed_through
            .is_some_and(|closed| date <= closed)
        {
            return Err(ApiError::Conflict("period_closed"));
        }
        if self.opening_date.is_some_and(|opening| date < opening) {
            return Err(ApiError::Validation(
                "date must not be before the opening balance".into(),
            ));
        }
        Ok(())
    }

    /// The document's exchange rate: `None` in the base currency, where `rate` must be left out,
    /// and the parsed `rate`, which is then required, in any other currency.
    pub fn doc_currency(
        &self,
        currency: Currency,
        rate: Option<&str>,
    ) -> Result<Option<ExchangeRate>, ApiError> {
        match (currency == self.base(), rate) {
            (true, None) => Ok(None),
            (true, Some(_)) => Err(ApiError::Validation(
                "rate must be left out when the currency is the base currency".into(),
            )),
            (false, None) => Err(ApiError::Validation(
                "rate is required when the currency is not the base currency".into(),
            )),
            (false, Some(text)) => parse_rate(text).map(Some),
        }
    }

    /// Splits a line's net amount into subtotal, tax and total ([`TaxLine::from_subtotal`]) and
    /// converts the subtotal and the tax to the base currency at `rate`, each rounded half away
    /// from zero. `rate` is `None` exactly when `subtotal` is in the base currency.
    pub fn money_line(
        &self,
        subtotal: Money,
        treatment: TaxTreatment,
        rate: Option<ExchangeRate>,
    ) -> Result<LineMoney, ApiError> {
        let line = TaxLine::from_subtotal(subtotal, treatment)?;
        let in_base = subtotal.currency == self.base();
        let (subtotal_base, tax_base) = match (in_base, rate) {
            (true, None) => (line.subtotal.minor, line.tax.minor),
            (false, Some(rate)) => (
                convert(line.subtotal, rate, self.base())?.minor,
                convert(line.tax, rate, self.base())?.minor,
            ),
            (true, Some(_)) => {
                return Err(ApiError::Backend(
                    "money_line: a base-currency amount with a rate".into(),
                ));
            }
            (false, None) => {
                return Err(ApiError::Backend(
                    "money_line: a foreign amount without a rate".into(),
                ));
            }
        };
        Ok(LineMoney {
            subtotal: line.subtotal.minor,
            tax: line.tax.minor,
            total: line.total.minor,
            subtotal_base,
            tax_base,
        })
    }

    /// A new active operation header created by the signed-in user. Its `journal_entry_id` is
    /// nil until [`PostingContext::record`] sets it.
    pub fn new_operation(
        &self,
        kind: OperationKind,
        date: NaiveDate,
        contact_id: Option<Uuid>,
        currency: Currency,
        rate: Option<ExchangeRate>,
        memo: String,
    ) -> Operation {
        Operation {
            id: Uuid::now_v7(),
            kind,
            date,
            contact_id,
            currency,
            rate,
            memo,
            status: OperationStatus::Active,
            related_id: None,
            cancels_id: None,
            journal_entry_id: Uuid::nil(),
            created_by: self.actor.user_id,
            created_at: Utc::now(),
        }
    }

    /// Builds and posts the entry, sets `op.journal_entry_id`, and writes the operation and its
    /// lines. Rows that reference the operation are written after this. Returns the posted
    /// entry, for callers that report an operation before the transaction commits.
    pub async fn record(
        &mut self,
        op: &mut Operation,
        lines: &[OperationLine],
        entry: EntryBuilder,
    ) -> Result<JournalEntry, ApiError> {
        let entry = entry.build()?;
        self.tx.post_journal_entry(&entry).await?;
        op.journal_entry_id = entry.id;
        self.tx.insert_operation(op).await?;
        if !lines.is_empty() {
            self.tx.insert_lines(lines).await?;
        }
        Ok(entry)
    }

    /// Adds a warning that [`PostingContext::finish`] returns with the operation.
    pub fn warn(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }

    /// Writes money movements of the operation: the only way an operation writes them. Each
    /// account that receives a negative movement is checked by [`PostingContext::finish`].
    pub async fn write_money_movements(&mut self, rows: &[MoneyMovement]) -> Result<(), ApiError> {
        if rows.is_empty() {
            return Ok(());
        }
        self.tx.insert_money_movements(rows).await?;
        for row in rows {
            if row.amount < 0 && !self.debited.contains(&row.account_id) {
                self.debited.push(row.account_id);
            }
        }
        Ok(())
    }

    /// Stores the actor's idempotency key, commits and reads the operation back with everything it
    /// wrote, together with the warnings collected with [`PostingContext::warn`] followed by a `negative_balance` warning
    /// for each account that received a negative movement and is now below zero in its own
    /// currency. Balances are read inside the transaction, just before the commit.
    ///
    /// If the commit succeeds but reading the detail back fails, the caller gets a `500` although
    /// the operation was recorded. A retry with the same idempotency key returns it; a client
    /// that sent no key should list operations before it retries.
    pub async fn finish(mut self, op_id: Uuid) -> Result<Posted, ApiError> {
        let mut warnings = std::mem::take(&mut self.warnings);
        for id in std::mem::take(&mut self.debited) {
            let (balance, _) = self.tx.money_account_balance(id).await?;
            if balance < 0 {
                let account = self.tx.money_account(id).await?;
                warnings.push(Warning::negative_balance(&account, balance));
            }
        }
        let answer = Answer {
            warnings,
            depreciation_ids: self.depreciation_ids,
        };
        idempotency::store_answer(self.tx.as_mut(), &self.actor, op_id, &answer).await?;
        self.tx.commit().await?;
        Ok((self.store.operation_detail(op_id).await?, answer.warnings))
    }

    /// [`PostingContext::finish`] for an operation that never warns, as an inventory adjustment.
    pub async fn commit(self, op_id: Uuid) -> Result<OperationDetail, ApiError> {
        let (detail, warnings) = self.finish(op_id).await?;
        debug_assert!(
            warnings.is_empty(),
            "an operation committed without its warnings dropped {warnings:?}"
        );
        Ok(detail)
    }
}

/// An exchange rate as a request states it: a positive decimal string with up to 6 decimals.
pub fn parse_rate(text: &str) -> Result<ExchangeRate, ApiError> {
    ExchangeRate::parse(text).map_err(|_| {
        ApiError::Validation(
            "rate must be a positive decimal number with at most 6 decimals".into(),
        )
    })
}

/// A reference to a row the request names, read from the store: an unknown id is a broken
/// request (`422`), not a missing resource.
pub fn referenced<T>(
    result: Result<T, gridflow_store::StoreError>,
    field: &str,
) -> Result<T, ApiError> {
    match result {
        Err(gridflow_store::StoreError::NotFound) => {
            Err(ApiError::Validation(format!("{field} does not exist")))
        }
        other => Ok(other?),
    }
}
