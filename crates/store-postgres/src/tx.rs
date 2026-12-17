//! The PostgreSQL [`StoreTx`].
//!
//! The transaction runs at READ COMMITTED: a statement that waits for a row lock re-reads the
//! newest committed row instead of failing with a serialization error. Lock methods take row
//! locks in the order documented on [`StoreTx`].

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::JournalEntry;
use gridflow_store::{
    BusinessSettings, REVERSED_ENTRY_NOT_FOUND, StoreError, StoreTx, validate_entry,
};
use sqlx::{Postgres, Transaction};

use crate::{SettingsRow, backend, encode_account, now};

/// A write transaction that owns its pooled connection. Dropping it rolls back.
pub(crate) struct PgTx {
    pub(crate) tx: Transaction<'static, Postgres>,
}

#[async_trait]
impl StoreTx for PgTx {
    async fn commit(self: Box<Self>) -> Result<(), StoreError> {
        self.tx.commit().await.map_err(backend)
    }

    async fn settings_for_posting(&mut self) -> Result<BusinessSettings, StoreError> {
        sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold
             FROM settings WHERE id = 1 FOR SHARE"
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()
    }

    async fn lock_settings(&mut self) -> Result<BusinessSettings, StoreError> {
        sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold
             FROM settings WHERE id = 1 FOR UPDATE"
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()
    }

    async fn set_closed_through(&mut self, date: NaiveDate) -> Result<(), StoreError> {
        let result = sqlx::query!("UPDATE settings SET closed_through = $1 WHERE id = 1", date)
            .execute(&mut *self.tx)
            .await
            .map_err(backend)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn post_journal_entry(&mut self, entry: &JournalEntry) -> Result<(), StoreError> {
        validate_entry(entry)?;
        if let Some(reversed) = entry.reverses {
            // Entries are never deleted, so the answer cannot change before commit.
            let exists = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM journal_entries WHERE id = $1) AS "exists!""#,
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
             VALUES ($1, $2, $3, $4, $5)",
            entry.id,
            entry.date,
            entry.memo,
            entry.reverses,
            now()
        )
        .execute(&mut *self.tx)
        .await
        .map_err(backend)?;
        for (line_no, line) in (0_i32..).zip(&entry.lines) {
            let (account_kind, account_key) = encode_account(&line.account);
            sqlx::query!(
                "INSERT INTO journal_lines
                     (entry_id, line_no, account_kind, account_key, debit, credit, category_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                entry.id,
                line_no,
                account_kind,
                account_key,
                line.debit,
                line.credit,
                line.category_id
            )
            .execute(&mut *self.tx)
            .await
            .map_err(backend)?;
        }
        Ok(())
    }
}
