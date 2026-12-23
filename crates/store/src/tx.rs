//! The transaction object every multi-step write runs in (owner decision 1B).
//!
//! Business rules live once, outside the engines: the caller begins a [`StoreTx`], locks and
//! reads what it needs, computes, writes and commits. Each engine only implements the small
//! reads, locks and writes below.
//!
//! **Locking.** On PostgreSQL the lock methods take row locks, always in this order to avoid
//! deadlocks: settings row → operations → products → serial items → open items → fixed assets,
//! and within each kind by ascending id. SQLite takes the database write lock when the
//! transaction begins (`BEGIN IMMEDIATE`), so there its lock methods are plain reads.
//!
//! An idempotency key ([`StoreTx::claim_idempotency_key`]) comes before all of them: it is the
//! first thing a transaction that uses one locks.
//!
//! One exception to ascending id among operations: a cancellation locks the operation it
//! cancels first and then that operation's `related_id` (the document a return or discount
//! reduces, or the purchase of a disposed asset), whatever their ids. This cannot deadlock
//! because no path locks a dependent operation after its source: returns, discounts and
//! disposals lock only their source operation, and nothing that already holds a source goes on
//! to lock an operation that refers to it.
//!
//! **Inventory.** The product lock is what serializes work on a product's stock: take it with
//! [`StoreTx::lock_products`] before reading the product's layers or serial items for any check,
//! and before writing them, so no method locks layers. A layer or serial item read before its
//! product was locked may already be stale and must be read again after the lock before a rule
//! is checked on it. Serial items are locked by [`StoreTx::serial_items`] and
//! [`StoreTx::lock_serial_items`], always after their products. Each call takes its rows in
//! ascending id, but a cancellation may call `serial_items` after `lock_serial_items` and so lock
//! units with lower ids after higher ones; that cannot deadlock because the product lock, taken
//! first, already serializes every transaction that touches that product's serial items.
//!
//! **Recipes.** On PostgreSQL [`Store::put_recipe`](crate::Store::put_recipe) and
//! [`Store::delete_recipe`](crate::Store::delete_recipe) follow the same order: they take shared
//! locks on the products they name, by ascending id, and then lock the recipe row. A shared lock
//! and [`StoreTx::lock_products`] wait for each other; two shared locks do not.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{Currency, ExchangeRate, JournalEntry, Quantity};
use uuid::Uuid;

use crate::{
    AssetStatus, BusinessSettings, Category, Consumption, Contact, CostAdjustment, CostCorrection,
    FixedAsset, IdempotencyRecord, InventoryLayer, LaterConsumption, MoneyAccount, MoneyMovement,
    OpenItem, Operation, OperationKind, OperationLine, OperationStatus, Product, Recipe,
    SerialItem, SerialMovement, SerialStatus, SettlementRow, StoreError,
};

/// An open write transaction, from [`Store::begin`](crate::Store::begin).
///
/// Nothing it writes is visible to others until [`StoreTx::commit`]. Dropping it without
/// committing rolls everything back, so any early return on an error leaves the store unchanged.
#[async_trait]
pub trait StoreTx: Send {
    /// Makes every write of this transaction durable and visible, and ends it.
    async fn commit(self: Box<Self>) -> Result<(), StoreError>;

    /// The record stored under an idempotency key, or `None` if the key is free. This
    /// transaction then holds the key until it ends.
    ///
    /// Call it before any lock method: two requests with the same key must meet here and nowhere
    /// else. On PostgreSQL it takes a transaction-level advisory lock on the key before reading,
    /// so a second transaction with the same key waits for the first to end, and then sees the
    /// record it committed or, if it rolled back, a free key. On SQLite the write lock already
    /// does that.
    async fn claim_idempotency_key(
        &mut self,
        key: Uuid,
    ) -> Result<Option<IdempotencyRecord>, StoreError>;

    /// Stores the record of a key claimed in this transaction with
    /// [`StoreTx::claim_idempotency_key`], for an operation already inserted. A key or an
    /// operation that already has a record, or an unknown user or operation, fails with
    /// [`StoreError::Backend`].
    async fn insert_idempotency_record(
        &mut self,
        record: &IdempotencyRecord,
    ) -> Result<(), StoreError>;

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

    /// The recipe of a product, lines by `line_no`, or `None` if it has none or there is no such
    /// product.
    ///
    /// A plain read. Call [`StoreTx::lock_products`] with the product first: writing or deleting
    /// a recipe waits for that lock, so the recipe cannot change until this transaction ends.
    async fn recipe(&mut self, product_id: Uuid) -> Result<Option<Recipe>, StoreError>;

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

    /// The dates of the operations named, whatever their status. Each distinct id appears once;
    /// an unknown id is simply absent from the map.
    ///
    /// A plain read that locks nothing, on both engines: an operation's date never changes, so
    /// it cannot go stale, and it takes no place in the lock order. It lets a caller that
    /// already holds some rows, such as the open items of a collection, compare their documents'
    /// dates without locking the documents.
    async fn operation_dates(
        &mut self,
        ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError>;

    /// The exchange rate of the newest operation in `currency` that has one, among the active
    /// operations dated on or before `on_or_before`: the latest by date and then id. `None` if
    /// there is none. A cancelled operation does not count, nor does one of the
    /// [`OperationKind::COPIES_SOURCE_RATE`] kinds (a cancellation, a return, a discount), which
    /// repeats the rate of its source document instead of recording one.
    ///
    /// A plain read that locks nothing, on both engines, so it takes no place in the lock order.
    /// A caller that checks the rate of an operation it is about to post reads this before
    /// writing that operation, or the operation would be its own reference.
    async fn latest_rate(
        &mut self,
        currency: Currency,
        on_or_before: NaiveDate,
    ) -> Result<Option<ExchangeRate>, StoreError>;

    /// The lines of an operation by line number. Empty if the operation has none or does not
    /// exist.
    async fn operation_lines(&mut self, id: Uuid) -> Result<Vec<OperationLine>, StoreError>;

    /// The lines of the active operations of `kind` whose `source` is a line of `operation_id`,
    /// such as the active customer returns of a sale, by operation id and then line number.
    /// Empty if there are none or `operation_id` does not exist.
    async fn lines_sourced_from(
        &mut self,
        operation_id: Uuid,
        kind: OperationKind,
    ) -> Result<Vec<OperationLine>, StoreError>;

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

    /// Writes an open item of an operation already inserted, created with nothing settled: its
    /// `outstanding_base` and `vat_pending_base` are also stored as the values it was created
    /// with, which [`ReportReader::open_items_at`](crate::ReportReader::open_items_at) starts
    /// from. Besides the constraint failures of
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

    /// The balance of a money account: the sums of `amount` and `amount_base` of its movements,
    /// rows this transaction wrote included. `(0, 0)` for an account without movements. A sum
    /// that does not fit in `i64` fails with [`StoreError::Backend`] instead of wrapping.
    async fn money_account_balance(&mut self, id: Uuid) -> Result<(i64, i64), StoreError>;

    /// The money movements an operation made, in ascending id order.
    async fn money_movements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<MoneyMovement>, StoreError>;

    /// The active operations that depend on `operation_id`: those whose `related_id` is it, and
    /// those, other than itself, with a settlement on one of its open items. Each appears once,
    /// ordered by date and then id.
    async fn dependents(&mut self, operation_id: Uuid) -> Result<Vec<Operation>, StoreError>;

    /// The layers of `product_id` that can still be sold from on `through`: active, with
    /// something remaining and dated on or before `through`, oldest first (by date, then id).
    /// `NaiveDate::MAX` reads every open layer.
    ///
    /// A plain read. Call [`StoreTx::lock_products`] first: the product lock is what keeps
    /// another transaction from taking the same goods, so a PostgreSQL implementation does not
    /// lock the layers themselves.
    async fn open_layers(
        &mut self,
        product_id: Uuid,
        through: NaiveDate,
    ) -> Result<Vec<InventoryLayer>, StoreError>;

    /// Writes a layer of an operation already inserted, of a product locked with
    /// [`StoreTx::lock_products`].
    ///
    /// A `qty_in` that is not positive, a `qty_remaining` outside `0..=qty_in` or a negative cost
    /// fails with [`StoreError::Invalid`]. Other constraint failures, such as an unknown
    /// reference or an id that already exists, are [`StoreError::Backend`]; checking references
    /// first is the caller's job.
    async fn insert_layer(&mut self, layer: &InventoryLayer) -> Result<(), StoreError>;

    /// The layers an operation created, whether or not they are active or used up, by line number
    /// and then id.
    async fn layers_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<InventoryLayer>, StoreError>;

    /// Reads layers by id, as they stand. The caller holds their products' locks, which is what
    /// keeps others from changing them.
    ///
    /// The result holds each distinct id once, in ascending id order, whatever the order of
    /// `ids`. If any id is unknown the whole call fails with [`StoreError::NotFound`].
    async fn layers_by_id(&mut self, ids: &[Uuid]) -> Result<Vec<InventoryLayer>, StoreError>;

    /// Stores what is left of a layer and whether it still counts. The caller must hold the
    /// product's lock.
    ///
    /// [`StoreError::NotFound`] for an unknown id; a `qty_remaining` above the layer's `qty_in`
    /// or a negative quantity or cost fails with [`StoreError::Invalid`].
    async fn update_layer(
        &mut self,
        id: Uuid,
        qty_remaining: Quantity,
        cost_remaining: i64,
        active: bool,
    ) -> Result<(), StoreError>;

    /// Stores a layer's new `cost_in` and `cost_remaining`, as a purchase discount on goods still
    /// in stock does. The caller must hold the product's lock.
    ///
    /// [`StoreError::NotFound`] for an unknown id; a negative cost fails with
    /// [`StoreError::Invalid`].
    async fn reprice_layer(
        &mut self,
        id: Uuid,
        cost_in: i64,
        cost_remaining: i64,
    ) -> Result<(), StoreError>;

    /// Writes what operation lines took from layers. A `quantity` that is not positive or a
    /// negative `cost` fails with [`StoreError::Invalid`]; other constraint failures are
    /// [`StoreError::Backend`], as for [`StoreTx::insert_layer`].
    async fn insert_consumptions(&mut self, rows: &[Consumption]) -> Result<(), StoreError>;

    /// What an operation took from layers, by line number and then layer id.
    async fn consumptions_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<Consumption>, StoreError>;

    /// The consumptions of the open layers of `product_id` (active, with something remaining) that
    /// matter to what those layers had on `date` and later: the ones of active operations dated
    /// after `date`, and the ones whose cancellation is dated after both `date` and the operation
    /// it cancels. One cancelled on its own date never counted and is left out. By layer id, then
    /// the day used, operation id and line number.
    ///
    /// A plain read, one query over the product's open layers: the caller holds the product's
    /// lock, as for [`StoreTx::open_layers`].
    async fn later_consumptions(
        &mut self,
        product_id: Uuid,
        date: NaiveDate,
    ) -> Result<Vec<LaterConsumption>, StoreError>;

    /// The latest date on which a consumption of the layer took effect or was undone: the date of
    /// each active operation that took from it, and the date of the cancellation of each cancelled
    /// one. A consumption cancelled on its own date never counted and is left out, as in
    /// [`StoreTx::later_consumptions`]. `None` if nothing else moved the layer, or if there is no
    /// such layer.
    ///
    /// A plain read: the caller holds the lock of the layer's product, as for
    /// [`StoreTx::open_layers`].
    async fn layer_last_moved(&mut self, layer_id: Uuid) -> Result<Option<NaiveDate>, StoreError>;

    /// What `cost_correction` operations did to the open layers (active, with something remaining)
    /// and the units in stock of `product_id`, by operation id and then target. One cancelled on
    /// its own date never counted and is left out, as in [`StoreTx::later_consumptions`].
    ///
    /// A plain read: the caller holds the product's lock, as for [`StoreTx::open_layers`].
    async fn cost_corrections(
        &mut self,
        product_id: Uuid,
    ) -> Result<Vec<CostCorrection>, StoreError>;

    /// The items of `product_id` whose serial is in `serials`, in the order of `serials`: for each
    /// serial, the live item (`in_stock` or `sold`) if there is one, else the newest item by id
    /// that is not `cancelled` (one that was `returned` to the supplier or `written_off`). Unknown
    /// serials, and serials whose only items are cancelled, are skipped, and a repeated serial is
    /// returned once, at its first position. A product has at most one live item per serial; the
    /// serial of an item that is not live is free for a new one, so a serial can have several
    /// items. A caller that asks whether a serial is taken looks at the status of what it gets
    /// ([`SerialStatus::is_live`](crate::SerialStatus::is_live)), not at whether it got anything.
    ///
    /// On PostgreSQL every item of those serials that is not cancelled is taken `FOR UPDATE`, in
    /// ascending id order, so a status change cannot race with a cancellation; the caller holds
    /// the product's lock first (products before items), which is what serializes operations on
    /// the same product. On SQLite this is a plain read.
    async fn serial_items(
        &mut self,
        product_id: Uuid,
        serials: &[String],
    ) -> Result<Vec<SerialItem>, StoreError>;

    /// Reads serial items by id and locks them for the rest of the transaction, as
    /// [`StoreTx::serial_items`] does; the caller holds their products' locks first.
    ///
    /// The result holds each distinct id once, in ascending id order, whatever the order of
    /// `ids`. If any id is unknown the whole call fails with [`StoreError::NotFound`]. On
    /// PostgreSQL the rows are taken `FOR UPDATE` in that order; on SQLite this is a plain read.
    async fn lock_serial_items(&mut self, ids: &[Uuid]) -> Result<Vec<SerialItem>, StoreError>;

    /// Writes a serial item of a product locked with [`StoreTx::lock_products`].
    ///
    /// A serial the product already has on a live item (`in_stock` or `sold`) fails with
    /// `Conflict("serial_taken")` and leaves the transaction usable; items that are `returned`,
    /// `written_off` or `cancelled` do not count. A negative cost fails with [`StoreError::Invalid`]; other constraint failures are
    /// [`StoreError::Backend`], as for [`StoreTx::insert_layer`].
    async fn insert_serial_item(&mut self, item: &SerialItem) -> Result<(), StoreError>;

    /// Changes the status of a serial item and, with `Some`, its cost. [`StoreError::NotFound`]
    /// for an unknown id; a negative cost fails with [`StoreError::Invalid`]. Making an item live
    /// (`in_stock` or `sold`) while another live item of the same product has its serial fails
    /// with `Conflict("serial_taken")`; callers check first (cancelling a supplier return or a
    /// write-off does), so this is a second guard. On PostgreSQL that failure aborts the
    /// transaction, so the caller rolls it back.
    async fn set_serial_status(
        &mut self,
        id: Uuid,
        status: SerialStatus,
        cost: Option<i64>,
    ) -> Result<(), StoreError>;

    /// Writes serial movements of operations and serial items already inserted. Constraint
    /// failures are [`StoreError::Backend`], as for [`StoreTx::insert_layer`].
    async fn insert_serial_movements(&mut self, rows: &[SerialMovement]) -> Result<(), StoreError>;

    /// For each of `ids` that has one, the day the unit last came into stock: the latest of the
    /// dates of the active operations of its `in` movements and the dates of the cancellations
    /// that brought it back, those of the operations of its `out` movements. A cancellation dated
    /// the same day as the operation it cancels does not count: the unit never left. Active `out`
    /// movements, `in` movements of cancelled operations, items without a date and unknown ids are
    /// left out. A plain read: the caller holds the items' products' locks.
    async fn serial_stock_dates(
        &mut self,
        ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError>;

    /// The serial movements an operation made, by line number and then serial item id.
    async fn serial_movements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<SerialMovement>, StoreError>;

    /// Writes how much operations already inserted lowered the cost of layers or serial items, or
    /// raised it with a negative `amount`. An `amount` of zero fails with
    /// [`StoreError::Invalid`]; other constraint failures are [`StoreError::Backend`], as for
    /// [`StoreTx::insert_layer`].
    async fn insert_cost_adjustments(&mut self, rows: &[CostAdjustment]) -> Result<(), StoreError>;

    /// The cost adjustments an operation made, by target: layers first, then serial items, each
    /// by ascending id.
    async fn cost_adjustments_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<CostAdjustment>, StoreError>;

    /// Writes a fixed asset of an operation already inserted.
    ///
    /// A `cost_base` that is not positive, an `annual_rate_bp` outside `1..=10_000` or an
    /// `accumulated_base` outside `0..=cost_base` fails with [`StoreError::Invalid`]. Other
    /// constraint failures, such as an unknown operation or an id that already exists, are
    /// [`StoreError::Backend`].
    async fn insert_fixed_asset(&mut self, asset: &FixedAsset) -> Result<(), StoreError>;

    /// Reads a fixed asset as it stands, without locking it: enough to learn which purchase
    /// bought it before locking that operation, which comes first in the lock order. Read it
    /// again with [`StoreTx::lock_fixed_assets`] before deciding anything on its state.
    /// [`StoreError::NotFound`] if there is no such asset.
    async fn fixed_asset(&mut self, id: Uuid) -> Result<FixedAsset, StoreError>;

    /// Reads fixed assets and locks them for the rest of the transaction.
    ///
    /// The result holds each distinct id once, in ascending id order, whatever the order of
    /// `ids`. If any id is unknown the whole call fails with [`StoreError::NotFound`]. On
    /// PostgreSQL the rows are taken `FOR UPDATE` in that order; on SQLite this is a plain read.
    /// Fixed assets come last in the lock order.
    async fn lock_fixed_assets(&mut self, ids: &[Uuid]) -> Result<Vec<FixedAsset>, StoreError>;

    /// Every `active` fixed asset, by ascending id, locked for the rest of the transaction as
    /// [`StoreTx::lock_fixed_assets`] does.
    async fn active_fixed_assets_for_update(&mut self) -> Result<Vec<FixedAsset>, StoreError>;

    /// Stores how far a fixed asset is depreciated, where it stands and the operation that
    /// disposed of it (`None` clears it). The caller holds the asset's lock.
    ///
    /// [`StoreError::NotFound`] for an unknown id; an `accumulated_base` outside
    /// `0..=cost_base` fails with [`StoreError::Invalid`]. An unknown disposal operation is
    /// [`StoreError::Backend`].
    async fn update_fixed_asset(
        &mut self,
        id: Uuid,
        depreciated_through: Option<NaiveDate>,
        accumulated_base: i64,
        status: AssetStatus,
        disposal_operation_id: Option<Uuid>,
    ) -> Result<(), StoreError>;

    /// Reads a journal entry with its lines in order, as [`Store::journal_entry`](crate::Store::journal_entry)
    /// does, inside the transaction. [`StoreError::NotFound`] if there is no such entry.
    async fn journal_entry(&mut self, id: Uuid) -> Result<JournalEntry, StoreError>;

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
