//! The transaction object every multi-step write runs in (owner decision 1B).
//!
//! Business rules live once, outside the engines: the caller begins a [`StoreTx`], locks and
//! reads what it needs, computes, writes and commits. Each engine only implements the small
//! reads, locks and writes below.
//!
//! **Locking.** On PostgreSQL the lock methods take row locks, always in this order to avoid
//! deadlocks: settings row → operations → products → open items → fixed assets, and within
//! each kind by ascending id. SQLite takes the database write lock when the transaction begins
//! (`BEGIN IMMEDIATE`), so there its lock methods are plain reads.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::JournalEntry;
use uuid::Uuid;

use crate::{BusinessSettings, Category, Contact, MoneyAccount, Product, StoreError};

/// An open write transaction, from [`Store::begin`](crate::Store::begin).
///
/// Nothing it writes is visible to others until [`StoreTx::commit`]. Dropping it without
/// committing rolls everything back, so any early return on an error leaves the store unchanged.
#[async_trait]
pub trait StoreTx: Send {
    /// Makes every write of this transaction durable and visible, and ends it.
    async fn commit(self: Box<Self>) -> Result<(), StoreError>;

    /// The settings, for an operation about to post on some date.
    ///
    /// On PostgreSQL the settings row is held `FOR SHARE` until the transaction ends, so a
    /// period close ([`StoreTx::lock_settings`]) waits for this posting to finish and a posting
    /// that starts later sees the new `closed_through`. [`StoreError::NotFound`] before
    /// [`Store::initialize`](crate::Store::initialize).
    async fn settings_for_posting(&mut self) -> Result<BusinessSettings, StoreError>;

    /// The settings, locked for change.
    ///
    /// On PostgreSQL the settings row is held `FOR UPDATE` until the transaction ends, which
    /// waits for and then blocks every other transaction that reads it through
    /// [`StoreTx::settings_for_posting`] or this method. [`StoreError::NotFound`] before
    /// [`Store::initialize`](crate::Store::initialize).
    async fn lock_settings(&mut self) -> Result<BusinessSettings, StoreError>;

    /// Stores a new `closed_through`. It only writes: checking that the date is a month end and
    /// moves forward is the caller's job. [`StoreError::NotFound`] before
    /// [`Store::initialize`](crate::Store::initialize).
    async fn set_closed_through(&mut self, date: NaiveDate) -> Result<(), StoreError>;

    /// [`StoreError::NotFound`] if there is no such category.
    async fn category(&mut self, id: Uuid) -> Result<Category, StoreError>;

    /// [`StoreError::NotFound`] if there is no such contact.
    async fn contact(&mut self, id: Uuid) -> Result<Contact, StoreError>;

    /// [`StoreError::NotFound`] if there is no such money account.
    async fn money_account(&mut self, id: Uuid) -> Result<MoneyAccount, StoreError>;

    /// Reads the products and locks them for the rest of the transaction.
    ///
    /// The result holds each distinct id once, in ascending id order, whatever the order of
    /// `ids`. If any id is unknown the whole call fails with [`StoreError::NotFound`]. On
    /// PostgreSQL the rows are taken with `FOR UPDATE` in that order, so concurrent callers queue
    /// instead of deadlocking; on SQLite this is a plain read.
    async fn lock_products(&mut self, ids: &[Uuid]) -> Result<Vec<Product>, StoreError>;

    /// Writes the entry header and all its lines, keeping the line order.
    ///
    /// The entry is checked with [`JournalEntry::validate`] first; a broken entry fails with
    /// [`StoreError::Invalid`] before anything is written. So does an entry whose `reverses`
    /// names an entry that does not exist (`"reversed entry not found"`). An id that already
    /// exists is an error.
    async fn post_journal_entry(&mut self, entry: &JournalEntry) -> Result<(), StoreError>;
}

/// The message of the [`StoreError::Invalid`] for a reversal of an unknown entry.
pub const REVERSED_ENTRY_NOT_FOUND: &str = "reversed entry not found";

/// Checks an entry before it is written, as [`StoreTx::post_journal_entry`] requires.
pub fn validate_entry(entry: &JournalEntry) -> Result<(), StoreError> {
    entry
        .validate()
        .map_err(|error| StoreError::Invalid(error.to_string()))
}

const _: () = {
    fn _store_tx_is_object_safe(_: Box<dyn StoreTx>) {}
};
