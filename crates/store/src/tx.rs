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

use crate::{
    BusinessSettings, Category, Contact, MoneyAccount, MoneyMovement, OpenItem, Operation,
    OperationKind, OperationLine, OperationStatus, Product, SettlementRow, StoreError,
};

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

    /// Writes an operation header.
    ///
    /// Its `journal_entry_id` must name an entry already posted in this transaction (or
    /// before), and the other ids it holds must exist. A row that breaks a constraint, such as
    /// an unknown reference or an id that already exists, fails with
    /// [`StoreError::Backend`]; checking references first is the caller's job.
    async fn insert_operation(&mut self, operation: &Operation) -> Result<(), StoreError>;

    /// Writes the lines of operations already inserted, in the given order. Constraint failures
    /// are [`StoreError::Backend`], as for [`StoreTx::insert_operation`].
    async fn insert_lines(&mut self, lines: &[OperationLine]) -> Result<(), StoreError>;

    /// Reads an operation and locks it for the rest of the transaction.
    ///
    /// [`StoreError::NotFound`] if there is no such operation. On PostgreSQL the row is taken
    /// `FOR UPDATE`, so concurrent callers queue; on SQLite this is a plain read.
    async fn lock_operation(&mut self, id: Uuid) -> Result<Operation, StoreError>;

    /// The lines of an operation by line number. Empty if the operation has none or does not
    /// exist.
    async fn operation_lines(&mut self, id: Uuid) -> Result<Vec<OperationLine>, StoreError>;

    /// Changes an operation's status. [`StoreError::NotFound`] if there is no such operation.
    async fn set_operation_status(
        &mut self,
        id: Uuid,
        status: OperationStatus,
    ) -> Result<(), StoreError>;

    /// Whether any active operation has a kind that is not in `excluding`.
    async fn active_operations_exist(
        &mut self,
        excluding: &[OperationKind],
    ) -> Result<bool, StoreError>;

    /// The active `opening` operation, if there is one.
    async fn active_opening(&mut self) -> Result<Option<Operation>, StoreError>;

    /// Writes an open item of an operation already inserted. Besides the constraint failures of
    /// [`StoreTx::insert_operation`], an `original` that is not positive or an `outstanding`
    /// outside `0..=original` fails with [`StoreError::Invalid`].
    async fn insert_open_item(&mut self, item: &OpenItem) -> Result<(), StoreError>;

    /// Reads open items and locks them for the rest of the transaction.
    ///
    /// The result holds each distinct id once, in ascending id order, whatever the order of
    /// `ids`. If any id is unknown the whole call fails with [`StoreError::NotFound`]. On
    /// PostgreSQL the rows are taken `FOR UPDATE` in that order; on SQLite this is a plain read.
    async fn lock_open_items(&mut self, ids: &[Uuid]) -> Result<Vec<OpenItem>, StoreError>;

    /// The open items an operation created, in ascending id order. An operation can have several.
    async fn open_items_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<OpenItem>, StoreError>;

    /// Stores what is left of an open item and whether it still counts.
    ///
    /// [`StoreError::NotFound`] for an unknown id; an `outstanding` outside `0..=original` fails
    /// with [`StoreError::Invalid`].
    async fn update_open_item(
        &mut self,
        id: Uuid,
        outstanding: i64,
        outstanding_base: i64,
        vat_pending_base: i64,
        active: bool,
    ) -> Result<(), StoreError>;

    /// Writes settlements of operations and open items already inserted. Constraint failures
    /// are [`StoreError::Backend`], as for [`StoreTx::insert_operation`]; an `amount` that is
    /// not positive fails with [`StoreError::Invalid`].
    async fn insert_settlements(&mut self, rows: &[SettlementRow]) -> Result<(), StoreError>;

    /// The settlements an operation made, in ascending id order.
    async fn settlements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<SettlementRow>, StoreError>;

    /// The settlements applied to an open item, in ascending id order.
    async fn settlements_for_open_item(
        &mut self,
        open_item_id: Uuid,
    ) -> Result<Vec<SettlementRow>, StoreError>;

    /// Writes money movements of operations and money accounts already inserted. Constraint
    /// failures are [`StoreError::Backend`], as for [`StoreTx::insert_operation`].
    async fn insert_money_movements(&mut self, rows: &[MoneyMovement]) -> Result<(), StoreError>;

    /// The money movements an operation made, in ascending id order.
    async fn money_movements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<MoneyMovement>, StoreError>;

    /// The active operations that depend on `operation_id`: those whose `related_id` is it, and
    /// those, other than itself, with a settlement on one of its open items. Each appears once,
    /// ordered by date and then id.
    async fn dependents(&mut self, operation_id: Uuid) -> Result<Vec<Operation>, StoreError>;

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
