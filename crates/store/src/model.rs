//! The rows a [`Store`](crate::Store) reads and writes.

use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::{
    AssetCategory, CategoryLevel, Currency, ExchangeRate, JournalEntry, Quantity, TaxTreatment,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What a user is allowed to do. Stored and serialized as its lowercase name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Bookkeeper,
    Viewer,
}

impl Role {
    /// The stable lowercase string stored in the database. Never change an existing value.
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Bookkeeper => "bookkeeper",
            Role::Viewer => "viewer",
        }
    }

    /// The inverse of [`Role::as_str`]. Only the exact lowercase names are accepted.
    pub fn parse(value: &str) -> Option<Role> {
        match value {
            "owner" => Some(Role::Owner),
            "bookkeeper" => Some(Role::Bookkeeper),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }
}

/// A stored user. The password hash is never part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

/// The data needed to create a user. It carries the password hash, so it is not serializable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub role: Role,
}

/// A login session. The token itself is never stored, only its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub user_agent: Option<String>,
}

/// The default [`BusinessSettings::serial_threshold`] of a business kept in MXN: 50,000.00 MXN
/// in minor units (spec §7.5, LISR art. 41, pending confirmation by an accountant).
pub const DEFAULT_MXN_SERIAL_THRESHOLD: i64 = 5_000_000;

/// The business-wide settings, written by [`Store::initialize`](crate::Store::initialize).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusinessSettings {
    pub business_name: String,
    pub base_currency: Currency,
    /// The last day of the last closed period. Operations dated on or before it are refused.
    /// `None` while no period has been closed.
    pub closed_through: Option<NaiveDate>,
    /// A unit cost, in base-currency minor units, above which GridFlow suggests tracking a
    /// product by serial number. `None` turns the suggestion off.
    pub serial_threshold: Option<i64>,
}

impl BusinessSettings {
    /// The settings of a new install: no period closed, and the serial-number suggestion at
    /// [`DEFAULT_MXN_SERIAL_THRESHOLD`] when the base currency is MXN, off otherwise.
    pub fn new(business_name: String, base_currency: Currency) -> BusinessSettings {
        let serial_threshold =
            (base_currency.code() == "MXN").then_some(DEFAULT_MXN_SERIAL_THRESHOLD);
        BusinessSettings {
            business_name,
            base_currency,
            closed_through: None,
            serial_threshold,
        }
    }
}

/// The canonical form of a username: surrounding whitespace removed, lower-cased.
///
/// Every [`Store`](crate::Store) method that takes a username applies it, so `Daniel` and
/// ` daniel ` are the same user.
pub fn normalize_username(username: &str) -> String {
    username.trim().to_lowercase()
}

/// Defines a snake_case enum that is stored as, and serialized to, the same fixed strings.
macro_rules! keyed_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $key:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Every variant.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The stable snake_case string stored in the database. Never change an existing
            /// value.
            pub fn key(&self) -> &'static str {
                match self {
                    $($name::$variant => $key),+
                }
            }

            /// The inverse of [`Self::key`].
            pub fn from_key(key: &str) -> Option<$name> {
                match key {
                    $($key => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

keyed_enum! {
    /// Whether a contact is bought from, sold to, or both.
    ContactKind {
        Customer => "customer",
        Supplier => "supplier",
        Both => "both",
    }
}

keyed_enum! {
    /// What a money account physically is.
    MoneyAccountKind {
        Cash => "cash",
        Bank => "bank",
        Card => "card",
        Other => "other",
    }
}

keyed_enum! {
    /// What a product is for. Services have no stock and are never serial tracked.
    ProductKind {
        Resale => "resale",
        RawMaterial => "raw_material",
        FinishedGood => "finished_good",
        Service => "service",
    }
}

/// An income statement category (spec §7.4). Names are unique within a level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub level: CategoryLevel,
    pub active: bool,
}

/// The data needed to create an active category. The level cannot be changed afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCategory {
    pub name: String,
    pub level: CategoryLevel,
}

/// A customer, a supplier or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub id: Uuid,
    pub name: String,
    pub kind: ContactKind,
    pub tax_id: Option<String>,
    pub active: bool,
}

/// The data needed to create an active contact. The kind cannot be changed afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewContact {
    pub name: String,
    pub kind: ContactKind,
    pub tax_id: Option<String>,
}

/// A place money is held, in one currency. Names are unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyAccount {
    pub id: Uuid,
    pub name: String,
    pub kind: MoneyAccountKind,
    pub currency: Currency,
    pub active: bool,
}

/// The data needed to create an active money account. Kind and currency cannot be changed
/// afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMoneyAccount {
    pub name: String,
    pub kind: MoneyAccountKind,
    pub currency: Currency,
}

/// Something the business buys, makes or sells. SKUs are unique when present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    pub id: Uuid,
    pub sku: Option<String>,
    pub name: String,
    pub kind: ProductKind,
    pub serial_tracked: bool,
    /// The unit of measure, such as `pza` or `m`.
    pub unit: String,
    /// The `revenue` category its sales post to.
    pub revenue_category_id: Option<Uuid>,
    pub active: bool,
}

/// The data needed to create an active product. Kind, serial tracking and unit cannot be changed
/// afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProduct {
    pub sku: Option<String>,
    pub name: String,
    pub kind: ProductKind,
    pub serial_tracked: bool,
    pub unit: String,
    pub revenue_category_id: Option<Uuid>,
}

keyed_enum! {
    /// What an operation is. Every operation posts one journal entry (spec §7).
    OperationKind {
        Opening => "opening",
        Purchase => "purchase",
        Sale => "sale",
        Expense => "expense",
        Collection => "collection",
        Payment => "payment",
        Transfer => "transfer",
        OwnerContribution => "owner_contribution",
        OwnerWithdrawal => "owner_withdrawal",
        InventoryAdjustment => "inventory_adjustment",
        CustomerReturn => "customer_return",
        SupplierReturn => "supplier_return",
        SaleDiscount => "sale_discount",
        PurchaseDiscount => "purchase_discount",
        AssetPurchase => "asset_purchase",
        AssetDisposal => "asset_disposal",
        Depreciation => "depreciation",
        Cancellation => "cancellation",
    }
}

impl OperationKind {
    /// The kinds of operation that copy the exchange rate of the operation they cancel, return or
    /// discount, on a later date, instead of recording one of their own. The rate of one of them
    /// is not a rate anyone stated on its date, so it is not a "last recorded rate".
    pub const COPIES_SOURCE_RATE: &'static [OperationKind] = &[
        OperationKind::Cancellation,
        OperationKind::CustomerReturn,
        OperationKind::SupplierReturn,
        OperationKind::SaleDiscount,
        OperationKind::PurchaseDiscount,
    ];
}

keyed_enum! {
    /// Whether an operation still counts. A cancelled operation keeps its rows and its entry,
    /// and the cancellation operation holds the reversing entry.
    OperationStatus {
        Active => "active",
        Cancelled => "cancelled",
    }
}

keyed_enum! {
    /// Which way an open item runs: money owed to the business or by it.
    OpenItemKind {
        Receivable => "receivable",
        Payable => "payable",
    }
}

/// The header of an operation: one business event and its one journal entry.
///
/// All amounts of its lines are in `currency`, converted to the base currency at `rate` (`None`
/// when `currency` is the base currency).
///
/// For a transfer, which has no lines, `currency` and `rate` are informational: `currency` is the
/// sending money account's and `rate` is only what the request stated. A transfer from a foreign
/// account into a base-currency account has `rate: None`. The base values of a transfer are in
/// its money movements and its journal entry, never `amount × rate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub id: Uuid,
    pub kind: OperationKind,
    pub date: NaiveDate,
    pub contact_id: Option<Uuid>,
    pub currency: Currency,
    pub rate: Option<ExchangeRate>,
    pub memo: String,
    pub status: OperationStatus,
    /// The operation this one belongs to, such as the sale a return is about.
    pub related_id: Option<Uuid>,
    /// The operation this one cancels. At most one cancellation exists per operation.
    pub cancels_id: Option<Uuid>,
    /// The entry the operation posted. It must exist before the operation is inserted.
    pub journal_entry_id: Uuid,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
}

/// One line of an operation. Money is in minor units of the operation's currency except the
/// `*_base` fields, which are in the base currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationLine {
    pub operation_id: Uuid,
    /// Starts at 0 and is unique within the operation.
    pub line_no: i32,
    pub product_id: Option<Uuid>,
    pub category_id: Option<Uuid>,
    pub fixed_asset_id: Option<Uuid>,
    pub description: String,
    pub quantity: Option<Quantity>,
    pub unit_price: Option<i64>,
    pub subtotal: i64,
    pub treatment: TaxTreatment,
    pub tax: i64,
    pub total: i64,
    pub subtotal_base: i64,
    pub tax_base: i64,
    /// The inventory cost taken by the line, in the base currency.
    pub cost_base: i64,
    /// The operation and line number this line reduces or reverses, such as the sale line a
    /// return is about.
    pub source: Option<(Uuid, i32)>,
}

/// An amount owed to the business (receivable) or by it (payable) that settlements pay down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    pub id: Uuid,
    pub operation_id: Uuid,
    pub kind: OpenItemKind,
    pub contact_id: Option<Uuid>,
    pub currency: Currency,
    pub due_date: Option<NaiveDate>,
    /// What was owed at the start, in minor units of `currency`. Positive.
    pub original: i64,
    /// What is still owed, between 0 and `original`.
    pub outstanding: i64,
    /// The base-currency value `outstanding` is carried at.
    pub outstanding_base: i64,
    /// The VAT, in the base currency, that has not yet moved from pending to collected or paid.
    pub vat_pending_base: i64,
    /// `false` once the item no longer counts, for example after its operation is cancelled.
    pub active: bool,
}

/// One payment or collection applied to an open item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementRow {
    pub id: Uuid,
    /// The collection or payment operation that made it.
    pub operation_id: Uuid,
    pub open_item_id: Uuid,
    /// How much of the open item it paid, in minor units of the item's currency. Positive.
    pub amount: i64,
    /// The base-currency value the paid part was carried at.
    pub carrying_base: i64,
    /// The base-currency value actually paid.
    pub paid_base: i64,
    /// The VAT moved from pending to collected or paid, in the base currency.
    pub vat_base: i64,
}

/// Money entering (positive) or leaving (negative) a money account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyMovement {
    pub id: Uuid,
    pub operation_id: Uuid,
    pub account_id: Uuid,
    /// In minor units of the account's currency.
    pub amount: i64,
    /// The same movement in the base currency.
    pub amount_base: i64,
}

keyed_enum! {
    /// Where one serial-tracked unit stands. Only `in_stock` units count as stock.
    SerialStatus {
        InStock => "in_stock",
        Sold => "sold",
        Returned => "returned",
        WrittenOff => "written_off",
        Cancelled => "cancelled",
    }
}

keyed_enum! {
    /// Which way a serial-tracked unit moved in an operation.
    Direction {
        In => "in",
        Out => "out",
    }
}

/// One batch of a product that came into stock together, at one cost. Sales take goods from the
/// oldest batch first (FIFO): by `date`, then by `id`.
///
/// Money is in minor units of the base currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryLayer {
    pub id: Uuid,
    pub product_id: Uuid,
    /// The operation that created the layer.
    pub operation_id: Uuid,
    /// The line of that operation the layer came from.
    pub line_no: i32,
    /// When the goods came in. Layers are consumed in ascending `date`.
    pub date: NaiveDate,
    /// What came in. Positive.
    pub qty_in: Quantity,
    /// What it cost, in total. Not negative.
    pub cost_in: i64,
    /// What has not been taken yet, between 0 and `qty_in`.
    pub qty_remaining: Quantity,
    /// The cost that goes with `qty_remaining`. Not negative.
    pub cost_remaining: i64,
    /// `false` once the layer no longer counts, for example after its operation is cancelled.
    pub active: bool,
}

/// Goods one operation line took from one layer, and the cost they carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumption {
    pub operation_id: Uuid,
    pub line_no: i32,
    pub layer_id: Uuid,
    /// Positive.
    pub quantity: Quantity,
    /// In the base currency. Not negative.
    pub cost: i64,
}

/// One unit of a serial-tracked product. A serial is unique within its product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialItem {
    pub id: Uuid,
    pub product_id: Uuid,
    pub serial: String,
    /// What the unit cost, in the base currency. Not negative.
    pub cost: i64,
    pub status: SerialStatus,
}

/// A serial-tracked unit coming in or going out in an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialMovement {
    pub serial_item_id: Uuid,
    pub operation_id: Uuid,
    pub line_no: i32,
    pub direction: Direction,
    /// The unit's cost at the time, in the base currency.
    pub cost: i64,
}

/// What an operation lowered the cost of: a layer or a serial-tracked unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CostTarget {
    Layer(Uuid),
    SerialItem(Uuid),
}

/// How much an operation, such as a purchase discount on goods still in stock, lowered the cost
/// of a layer or a serial item, so that cancelling it can add exactly that back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostAdjustment {
    pub operation_id: Uuid,
    pub target: CostTarget,
    /// What came off the cost, in minor units of the base currency. Positive.
    pub amount: i64,
}

keyed_enum! {
    /// Where a fixed asset stands. Only `active` assets depreciate.
    AssetStatus {
        Active => "active",
        Disposed => "disposed",
        Cancelled => "cancelled",
    }
}

/// A fixed asset bought by an `asset_purchase` operation (spec §7.9). Money is in minor units of
/// the base currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedAsset {
    pub id: Uuid,
    /// The `asset_purchase` operation that bought it, or the `opening` that loaded it.
    pub operation_id: Uuid,
    pub name: String,
    pub category: AssetCategory,
    /// What it cost before tax. Positive.
    pub cost_base: i64,
    /// The straight-line annual depreciation rate in basis points, from 1 to 10 000.
    pub annual_rate_bp: u32,
    /// When it started being used. Depreciation starts the month after.
    pub in_service_date: NaiveDate,
    /// The month end of the last depreciation posted, `None` before the first one.
    pub depreciated_through: Option<NaiveDate>,
    /// The depreciation posted so far, from 0 to `cost_base`.
    pub accumulated_base: i64,
    pub status: AssetStatus,
    /// The `asset_disposal` operation that took it out of use, while it is disposed.
    pub disposal_operation_id: Option<Uuid>,
}

/// What a product has in stock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockRow {
    pub product_id: Uuid,
    pub on_hand: Quantity,
    /// The cost of `on_hand`, in minor units of the base currency.
    pub value_base: i64,
}

/// An operation with everything it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationDetail {
    pub operation: Operation,
    /// By line number.
    pub lines: Vec<OperationLine>,
    /// By id.
    pub settlements: Vec<SettlementRow>,
    /// By id.
    pub movements: Vec<MoneyMovement>,
    pub entry: JournalEntry,
}

/// Narrows [`Store::list_operations`](crate::Store::list_operations). Every field left as
/// `None` matches everything; `from` and `to` are inclusive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OperationFilter {
    pub kind: Option<OperationKind>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub status: Option<OperationStatus>,
    pub contact_id: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_keys_match_serde<T>(all: &[T], key: impl Fn(&T) -> &'static str)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        for variant in all {
            let json = serde_json::to_string(variant).unwrap();
            assert_eq!(json, format!("\"{}\"", key(variant)));
            assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), variant);
        }
    }

    #[test]
    fn contact_kinds_have_stable_keys() {
        assert_keys_match_serde(ContactKind::ALL, ContactKind::key);
        let keys: Vec<_> = ContactKind::ALL.iter().map(ContactKind::key).collect();
        assert_eq!(keys, ["customer", "supplier", "both"]);
    }

    #[test]
    fn money_account_kinds_have_stable_keys() {
        assert_keys_match_serde(MoneyAccountKind::ALL, MoneyAccountKind::key);
        let keys: Vec<_> = MoneyAccountKind::ALL
            .iter()
            .map(MoneyAccountKind::key)
            .collect();
        assert_eq!(keys, ["cash", "bank", "card", "other"]);
    }

    #[test]
    fn product_kinds_have_stable_keys() {
        assert_keys_match_serde(ProductKind::ALL, ProductKind::key);
        let keys: Vec<_> = ProductKind::ALL.iter().map(ProductKind::key).collect();
        assert_eq!(keys, ["resale", "raw_material", "finished_good", "service"]);
    }

    #[test]
    fn operation_kinds_have_stable_keys() {
        assert_keys_match_serde(OperationKind::ALL, OperationKind::key);
        let keys: Vec<_> = OperationKind::ALL.iter().map(OperationKind::key).collect();
        assert_eq!(
            keys,
            [
                "opening",
                "purchase",
                "sale",
                "expense",
                "collection",
                "payment",
                "transfer",
                "owner_contribution",
                "owner_withdrawal",
                "inventory_adjustment",
                "customer_return",
                "supplier_return",
                "sale_discount",
                "purchase_discount",
                "asset_purchase",
                "asset_disposal",
                "depreciation",
                "cancellation",
            ]
        );
    }

    #[test]
    fn operation_statuses_and_open_item_kinds_have_stable_keys() {
        assert_keys_match_serde(OperationStatus::ALL, OperationStatus::key);
        let keys: Vec<_> = OperationStatus::ALL
            .iter()
            .map(OperationStatus::key)
            .collect();
        assert_eq!(keys, ["active", "cancelled"]);
        assert_keys_match_serde(OpenItemKind::ALL, OpenItemKind::key);
        let keys: Vec<_> = OpenItemKind::ALL.iter().map(OpenItemKind::key).collect();
        assert_eq!(keys, ["receivable", "payable"]);
    }

    #[test]
    fn keys_round_trip_and_unknown_keys_are_refused() {
        for kind in ContactKind::ALL {
            assert_eq!(ContactKind::from_key(kind.key()), Some(*kind));
        }
        for kind in MoneyAccountKind::ALL {
            assert_eq!(MoneyAccountKind::from_key(kind.key()), Some(*kind));
        }
        for kind in ProductKind::ALL {
            assert_eq!(ProductKind::from_key(kind.key()), Some(*kind));
        }
        for bad in ["", "Customer", "CUSTOMER", " customer", "rawmaterial"] {
            assert_eq!(ContactKind::from_key(bad), None, "{bad:?}");
            assert_eq!(ProductKind::from_key(bad), None, "{bad:?}");
        }
        assert_eq!(MoneyAccountKind::from_key("Cash"), None);
        for kind in OperationKind::ALL {
            assert_eq!(OperationKind::from_key(kind.key()), Some(*kind));
        }
        for kind in OperationStatus::ALL {
            assert_eq!(OperationStatus::from_key(kind.key()), Some(*kind));
        }
        for kind in OpenItemKind::ALL {
            assert_eq!(OpenItemKind::from_key(kind.key()), Some(*kind));
        }
        assert_eq!(OperationKind::from_key("Sale"), None);
        assert_eq!(OperationStatus::from_key("canceled"), None);
        assert_eq!(OpenItemKind::from_key("payables"), None);
    }

    #[test]
    fn serial_statuses_and_directions_have_stable_keys() {
        assert_keys_match_serde(SerialStatus::ALL, SerialStatus::key);
        let keys: Vec<_> = SerialStatus::ALL.iter().map(SerialStatus::key).collect();
        assert_eq!(
            keys,
            ["in_stock", "sold", "returned", "written_off", "cancelled"]
        );
        assert_keys_match_serde(Direction::ALL, Direction::key);
        let keys: Vec<_> = Direction::ALL.iter().map(Direction::key).collect();
        assert_eq!(keys, ["in", "out"]);
        for status in SerialStatus::ALL {
            assert_eq!(SerialStatus::from_key(status.key()), Some(*status));
        }
        for direction in Direction::ALL {
            assert_eq!(Direction::from_key(direction.key()), Some(*direction));
        }
        assert_eq!(SerialStatus::from_key("In_Stock"), None);
        assert_eq!(SerialStatus::from_key("written-off"), None);
        assert_eq!(Direction::from_key("IN"), None);
    }

    #[test]
    fn asset_statuses_have_stable_keys() {
        assert_keys_match_serde(AssetStatus::ALL, AssetStatus::key);
        let keys: Vec<_> = AssetStatus::ALL.iter().map(AssetStatus::key).collect();
        assert_eq!(keys, ["active", "disposed", "cancelled"]);
        for status in AssetStatus::ALL {
            assert_eq!(AssetStatus::from_key(status.key()), Some(*status));
        }
        assert_eq!(AssetStatus::from_key("Active"), None);
    }

    #[test]
    fn the_default_filter_matches_everything() {
        let filter = OperationFilter::default();
        assert_eq!(
            (
                filter.kind,
                filter.from,
                filter.to,
                filter.status,
                filter.contact_id
            ),
            (None, None, None, None, None)
        );
    }
}
