//! The SQLite [`StoreTx`].
//!
//! The transaction starts with `BEGIN IMMEDIATE`, so it holds the database write lock from the
//! start and the lock methods are plain reads.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::JournalEntry;
use gridflow_store::{
    BusinessSettings, Category, Contact, MoneyAccount, Product, REVERSED_ENTRY_NOT_FOUND,
    StoreError, StoreTx, validate_entry,
};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{
    backend, encode_account, encode_date, encode_timestamp, fetch_category, fetch_contact,
    fetch_money_account, fetch_product, fetch_settings, now,
};

/// A write transaction that owns its pooled connection. Dropping it rolls back.
pub(crate) struct SqliteTx {
    pub(crate) tx: Transaction<'static, Sqlite>,
}

#[async_trait]
impl StoreTx for SqliteTx {
    async fn commit(self: Box<Self>) -> Result<(), StoreError> {
        self.tx.commit().await.map_err(backend)
    }

    async fn settings_for_posting(&mut self) -> Result<BusinessSettings, StoreError> {
        fetch_settings(&mut *self.tx).await
    }

    async fn lock_settings(&mut self) -> Result<BusinessSettings, StoreError> {
        fetch_settings(&mut *self.tx).await
    }

    async fn set_closed_through(&mut self, date: NaiveDate) -> Result<(), StoreError> {
        let closed_through = encode_date(date)?;
        let result = sqlx::query!(
            "UPDATE settings SET closed_through = ? WHERE id = 1",
            closed_through
        )
        .execute(&mut *self.tx)
        .await
        .map_err(backend)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn category(&mut self, id: Uuid) -> Result<Category, StoreError> {
        fetch_category(&mut *self.tx, id).await
    }

    async fn contact(&mut self, id: Uuid) -> Result<Contact, StoreError> {
        fetch_contact(&mut *self.tx, id).await
    }

    async fn money_account(&mut self, id: Uuid) -> Result<MoneyAccount, StoreError> {
        fetch_money_account(&mut *self.tx, id).await
    }

    async fn lock_products(&mut self, ids: &[Uuid]) -> Result<Vec<Product>, StoreError> {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        let mut products = Vec::with_capacity(ids.len());
        for id in ids {
            products.push(fetch_product(&mut *self.tx, id).await?);
        }
        Ok(products)
    }

    async fn post_journal_entry(&mut self, entry: &JournalEntry) -> Result<(), StoreError> {
        validate_entry(entry)?;
        let entry_date = encode_date(entry.date)?;
        let created_at = encode_timestamp(now())?;
        let reverses = entry.reverses.map(|id| id.hyphenated());
        if let Some(reversed) = reverses {
            let exists = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM journal_entries WHERE id = ?) AS "exists!: bool""#,
                reversed
            )
            .fetch_one(&mut *self.tx)
            .await
            .map_err(backend)?;
            if !exists {
                return Err(StoreError::Invalid(REVERSED_ENTRY_NOT_FOUND.to_owned()));
            }
        }
        sqlx::query!(
            "INSERT INTO journal_entries (id, entry_date, memo, reverses_id, created_at)
             VALUES (?, ?, ?, ?, ?)",
            entry.id.hyphenated(),
            entry_date,
            entry.memo,
            reverses,
            created_at
        )
        .execute(&mut *self.tx)
        .await
        .map_err(backend)?;
        for (line_no, line) in (0_i64..).zip(&entry.lines) {
            let (account_kind, account_key) = encode_account(&line.account);
            sqlx::query!(
                "INSERT INTO journal_lines
                     (entry_id, line_no, account_kind, account_key, debit, credit, category_id)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
                entry.id.hyphenated(),
                line_no,
                account_kind,
                account_key,
                line.debit,
                line.credit,
                line.category_id.map(|id| id.hyphenated())
            )
            .execute(&mut *self.tx)
            .await
            .map_err(backend)?;
        }
        Ok(())
    }
}
