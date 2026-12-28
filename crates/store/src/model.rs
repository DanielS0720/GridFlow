//! The rows a [`Store`](crate::Store) reads and writes.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::{
    AssetCategory, CategoryLevel, Currency, ExchangeRate, IsrBasis, IsrConfig, JournalEntry,
    Quantity, TaxRegime, TaxTreatment,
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

/// The default [`BusinessSettings::vat_rates_bp`]: 16 %, 8 % and 0 %, the rates of the Mexican
/// VAT law (spec §7.3). It matches the column default of migration 0011.
pub const DEFAULT_VAT_RATES_BP: [u32; 3] = [1600, 800, 0];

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
    /// The month (1 = January, 12 = December) in which the fiscal year starts.
    pub fiscal_year_start_month: u32,
    /// The tax regime and, for the rate-based ones, its rate and basis. The API stores the
    /// normalised result of [`IsrConfig::validate`].
    pub isr: IsrConfig,
    /// The language reports use unless the request asks for another: `es` or `en`.
    pub report_language: String,
    /// The VAT rates, in basis points (1600 = 16 %), a line can pick from, in the order they are
    /// offered. The first is the default for new lines. "Exempt" is not a rate: the app always
    /// offers it besides these.
    pub vat_rates_bp: Vec<u32>,
}

impl BusinessSettings {
    /// The settings of a new install: no period closed, the serial-number suggestion at
    /// [`DEFAULT_MXN_SERIAL_THRESHOLD`] when the base currency is MXN and off otherwise, a fiscal
    /// year that starts in January, no tax regime, reports in Spanish and VAT rates of 16 %, 8 %
    /// and 0 %.
    pub fn new(business_name: String, base_currency: Currency) -> BusinessSettings {
        let serial_threshold =
            (base_currency.code() == "MXN").then_some(DEFAULT_MXN_SERIAL_THRESHOLD);
        BusinessSettings {
            business_name,
            base_currency,
            closed_through: None,
            serial_threshold,
            fiscal_year_start_month: 1,
            isr: IsrConfig {
                regime: TaxRegime::None,
                rate_bp: None,
                basis: None,
            },
            report_language: "es".to_owned(),
            vat_rates_bp: DEFAULT_VAT_RATES_BP.to_vec(),
        }
    }
}

/// The business identity printed on reports: who the business is and its brand colours.
///
/// There is one profile, written by [`Store::initialize`](crate::Store::initialize) with every
/// text field empty and the default colours. Checking the values (lengths, `#RRGGBB` colours) is
/// the API's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusinessProfile {
    pub legal_name: Option<String>,
    pub tax_id: Option<String>,
    pub address: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub website: Option<String>,
    /// `#RRGGBB`, upper case. New installs start at `#1F2937`.
    pub brand_primary: String,
    /// `#RRGGBB`, upper case. New installs start at `#4B5563`.
    pub brand_secondary: String,
    /// `#RRGGBB`, upper case. New installs start at `#1565C0`.
    pub brand_accent: String,
}

/// The business logo, kept in the database so that it travels with backups (owner decision
/// D6-A). The API stores it only after checking and, for SVG, sanitising it.
#[derive(Clone, PartialEq, Eq)]
pub struct Logo {
    /// `image/png`, `image/jpeg` or `image/svg+xml`.
    pub media_type: String,
    pub bytes: Vec<u8>,
    /// The SHA-256 digest of `bytes`.
    pub sha256: [u8; 32],
    pub updated_at: DateTime<Utc>,
}

/// The bytes are left out: a logo can be a megabyte.
impl std::fmt::Debug for Logo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Logo")
            .field("media_type", &self.media_type)
            .field("len", &self.bytes.len())
            .field("sha256", &self.sha256)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// The stored form of an [`IsrConfig`]: the regime key, the rate and the basis key, as the
/// `tax_regime`, `isr_rate_bp` and `isr_basis` columns hold them.
pub fn isr_columns(isr: &IsrConfig) -> (&'static str, Option<u32>, Option<&'static str>) {
    (
        isr.regime.key(),
        isr.rate_bp,
        isr.basis.as_ref().map(IsrBasis::key),
    )
}

/// The inverse of [`isr_columns`]. A regime or basis key GridFlow does not know, or a rate that
/// is not a `u32`, is a corrupt row and gives the reason.
pub fn isr_from_columns(
    regime: &str,
    rate_bp: Option<i64>,
    basis: Option<&str>,
) -> Result<IsrConfig, String> {
    let regime =
        TaxRegime::from_key(regime).ok_or_else(|| format!("unknown tax regime {regime:?}"))?;
    let rate_bp = rate_bp
        .map(|rate| u32::try_from(rate).map_err(|_| format!("tax rate {rate} is out of range")))
        .transpose()?;
    let basis = basis
        .map(|key| IsrBasis::from_key(key).ok_or_else(|| format!("unknown tax basis {key:?}")))
        .transpose()?;
    Ok(IsrConfig {
        regime,
        rate_bp,
        basis,
    })
}

/// The stored form of [`BusinessSettings::vat_rates_bp`]: the rates as decimal numbers separated
/// by commas, as the `vat_rates_bp` column holds them (`1600,800,0`).
pub fn vat_rates_column(rates: &[u32]) -> String {
    rates
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// The inverse of [`vat_rates_column`]. The text must be one or more `u32` written with ASCII
/// digits only, separated by single commas: no spaces, signs or empty items. Anything else is a
/// corrupt row and gives the reason.
pub fn vat_rates_from_column(column: &str) -> Result<Vec<u32>, String> {
    if column.is_empty() {
        return Err("the list holds no rate".to_owned());
    }
    column
        .split(',')
        .map(|item| {
            let digits = !item.is_empty() && item.bytes().all(|byte| byte.is_ascii_digit());
            digits
                .then(|| item.parse::<u32>().ok())
                .flatten()
                .ok_or_else(|| format!("rate {item:?} is not a whole number of basis points"))
        })
        .collect()
}

/// The canonical form of a username: surrounding whitespace removed, lower-cased.
///
/// Every [`Store`](crate::Store) method that takes a username applies it, so `Daniel` and
/// ` daniel ` are the same user.
pub fn normalize_username(username: &str) -> String {
    username.trim().to_lowercase()
}

/// The comparison key of a product SKU or name: surrounding whitespace removed, then lower-cased
/// with Unicode lowercasing (`to_lowercase`, not full case folding: `ß` and `SS` differ), so `ÁRBOL` and `árbol` are the same key. Accents stay
/// significant: `cafe` and `café` are different keys.
///
/// Products are unique by key, not by the text as typed. The engines store the key next to the
/// text because SQLite's `lower()` only folds ASCII, so the key is always computed here.
pub fn product_key(text: &str) -> String {
    text.trim().to_lowercase()
}

/// A product as the startup backfill of product keys sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductKeyRow {
    pub id: Uuid,
    pub sku: Option<String>,
    pub name: String,
    pub sku_key: Option<String>,
    pub name_key: Option<String>,
}

/// What the backfill writes for one product that had no keys yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductKeyFix {
    pub id: Uuid,
    pub sku: Option<String>,
    pub name: String,
    pub sku_key: Option<String>,
    pub name_key: String,
    /// The name was already taken by an older product, so a number was added to it.
    pub name_renamed: bool,
    /// The SKU was already taken by an older product, so a number was added to it.
    pub sku_renamed: bool,
}

/// Plans the keys for the products that have none, as the startup backfill writes them: in id
/// order (ids are time-ordered, so oldest first), so the oldest product of a group that now
/// collides keeps its name and SKU and every newer one is renamed, never merged and never
/// refused.
///
/// A renamed name becomes `"<name> (2)"`, then `"(3)"` and so on, and a renamed SKU becomes
/// `"<sku>-2"`, `"-3"`, taking the first number whose key is free. Names and SKUs that nobody
/// else shares are kept as they are first, so a product already called `Cable (2)` is never
/// renamed to make room for a duplicate of `Cable`. Products that already have keys keep them
/// and reserve them; only products without keys appear in the result.
pub fn plan_product_key_backfill(rows: &[ProductKeyRow]) -> Vec<ProductKeyFix> {
    let mut rows: Vec<&ProductKeyRow> = rows.iter().collect();
    rows.sort_by_key(|row| row.id);
    let mut taken_names: HashSet<String> =
        rows.iter().filter_map(|row| row.name_key.clone()).collect();
    let mut taken_skus: HashSet<String> =
        rows.iter().filter_map(|row| row.sku_key.clone()).collect();
    let names = assign_keys(
        &mut taken_names,
        rows.iter()
            .filter(|row| row.name_key.is_none())
            .map(|row| (row.id, row.name.as_str())),
        |name, n| format!("{} ({n})", name.trim()),
    );
    let skus = assign_keys(
        &mut taken_skus,
        rows.iter()
            .filter(|row| row.sku_key.is_none())
            .filter_map(|row| row.sku.as_deref().map(|sku| (row.id, sku))),
        |sku, n| format!("{}-{n}", sku.trim()),
    );

    rows.iter()
        .filter(|row| names.contains_key(&row.id) || skus.contains_key(&row.id))
        .map(|row| {
            let name = names.get(&row.id);
            let sku = skus.get(&row.id);
            ProductKeyFix {
                id: row.id,
                sku: sku.map_or_else(|| row.sku.clone(), |sku| Some(sku.text.clone())),
                name: name.map_or_else(|| row.name.clone(), |name| name.text.clone()),
                sku_key: sku
                    .map(|sku| sku.key.clone())
                    .or_else(|| row.sku_key.clone()),
                name_key: name
                    .map(|name| name.key.clone())
                    .or_else(|| row.name_key.clone())
                    .unwrap_or_default(),
                name_renamed: name.is_some_and(|name| name.renamed),
                sku_renamed: sku.is_some_and(|sku| sku.renamed),
            }
        })
        .collect()
}

/// The text and key a name or SKU ends up with in the backfill, and whether it was renamed.
struct Assigned {
    text: String,
    key: String,
    renamed: bool,
}

/// Gives every `(id, text)` a key not in `taken`, and adds the keys it hands out to `taken`. The
/// first of each group of equal keys keeps its text; the others get the first free
/// `numbered(text, n)` for `n` = 2, 3, ….
fn assign_keys<'a>(
    taken: &mut HashSet<String>,
    texts: impl Iterator<Item = (Uuid, &'a str)>,
    numbered: impl Fn(&str, u64) -> String,
) -> HashMap<Uuid, Assigned> {
    let mut assigned = HashMap::new();
    let mut collided = Vec::new();
    for (id, text) in texts {
        let key = product_key(text);
        if taken.insert(key.clone()) {
            assigned.insert(
                id,
                Assigned {
                    text: text.to_owned(),
                    key,
                    renamed: false,
                },
            );
        } else {
            collided.push((id, text));
        }
    }
    for (id, text) in collided {
        let mut n = 2;
        let (text, key) = loop {
            let candidate = numbered(text, n);
            let key = product_key(&candidate);
            if taken.insert(key.clone()) {
                break (candidate, key);
            }
            n += 1;
        };
        assigned.insert(
            id,
            Assigned {
                text,
                key,
                renamed: true,
            },
        );
    }
    assigned
}

/// Defines a snake_case enum that is stored as, and serialized to, the same fixed strings.
macro_rules! keyed_enum {
    ($(#[$meta:meta])* $name:ident {
        $($(#[$variant_meta:meta])* $variant:ident => $key:literal),+ $(,)?
    }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($(#[$variant_meta])* $variant),+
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

/// Something the business buys, makes or sells. SKUs (when present) and names are unique by
/// [`product_key`], whatever their upper/lower case.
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

/// One input of a [`Recipe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeLine {
    /// Starts at 0 and is unique within the recipe.
    pub line_no: i32,
    pub input_product_id: Uuid,
    /// How much the whole recipe takes, in `unit`.
    pub quantity: Quantity,
    /// The unit `quantity` is written in, which may differ from the input product's.
    pub unit: String,
}

/// How a finished good is made: what `yield_qty` units of it take. A product has at most one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// The finished good the recipe makes.
    pub product_id: Uuid,
    pub yield_qty: Quantity,
    pub notes: String,
    pub lines: Vec<RecipeLine>,
    pub updated_at: DateTime<Utc>,
    pub updated_by: Uuid,
}

/// The data needed to write a product's recipe, replacing the one it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRecipe {
    pub product_id: Uuid,
    pub yield_qty: Quantity,
    pub notes: String,
    pub lines: Vec<RecipeLine>,
    pub updated_by: Uuid,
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
        /// Raw materials turned into a finished good (spec §7.6).
        Production => "production",
        /// A new cost for what is left of an opening's goods (spec §18, point 51).
        CostCorrection => "cost_correction",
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
    /// Why an inventory adjustment line changed stock (spec §7.7).
    AdjustmentKind {
        /// Goods lost, damaged or spoiled: posted to Shrinkage. Only takes stock out.
        Shrinkage => "shrinkage",
        /// A physical count that differs from the system: a shortage goes to Other expenses, a
        /// surplus to Other income.
        Count => "count",
    }
}

keyed_enum! {
    /// Which side of a production order a line is on (spec §7.6).
    ProductionRole {
        /// Goods the order took out of stock.
        Input => "input",
        /// The finished good the order put into stock.
        Output => "output",
    }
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

/// A row of [`Store::list_operations`](crate::Store::list_operations).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedOperation {
    pub operation: Operation,
    /// What a production order made. `None` on every other kind.
    pub produced: Option<Produced>,
}

/// What a production order made: its output line, and the unit of the product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Produced {
    pub product_id: Uuid,
    /// The product's name when the order was recorded.
    pub name: String,
    pub quantity: Quantity,
    /// The product's own unit, which `quantity` is in.
    pub unit: String,
    /// What the goods were worth when the order put them into stock, in the base currency.
    pub cost_base: i64,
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
    /// Why an `inventory_adjustment` line changed stock. `None` on every other line, and on
    /// adjustment lines written before it was recorded whose kind could not be told from the
    /// ledger ("unclassified").
    pub adjustment_kind: Option<AdjustmentKind>,
    /// Whether a `production` line went in or came out. `None` on every other line.
    pub production_role: Option<ProductionRole>,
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

impl SerialStatus {
    /// Whether a unit with this status holds its serial number: only `in_stock` and `sold` do.
    /// The serial of a unit that was returned to the supplier, written off or cancelled is free
    /// for another unit, while a `sold` unit keeps it because a customer return brings that same
    /// unit back to `in_stock`.
    pub fn is_live(self) -> bool {
        matches!(self, SerialStatus::InStock | SerialStatus::Sold)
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

/// A consumption that makes what its layer had on some day from a given date on differ from what
/// remains of it now: an active one dated after that date, whose goods were still there, or one
/// whose cancellation is dated after that date, whose goods were gone from `used_on` until the
/// day before `back_on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaterConsumption {
    pub layer_id: Uuid,
    /// The date of the operation.
    pub used_on: NaiveDate,
    /// The date of the cancellation, after `used_on`; `None` for an active operation.
    pub back_on: Option<NaiveDate>,
    /// Positive.
    pub quantity: Quantity,
    /// In the base currency. Not negative.
    pub cost: i64,
}

/// One unit of a serial-tracked product. A serial is held by at most one live unit
/// ([`SerialStatus::is_live`]) of its product; units returned to the supplier, written off or
/// cancelled free it, so the same serial can appear on several items.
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

/// What an operation changed the cost of: a layer or a serial-tracked unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CostTarget {
    Layer(Uuid),
    SerialItem(Uuid),
}

/// How much an operation lowered the cost of a layer or a serial item (a purchase discount on
/// goods still in stock) or raised it (a cost correction), so that cancelling it can undo exactly
/// that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostAdjustment {
    pub operation_id: Uuid,
    pub target: CostTarget,
    /// What came off the cost, in minor units of the base currency. Negative when the cost went
    /// up; never zero.
    pub amount: i64,
}

/// What a purchase discount or a cost correction did to the cost of a layer or a serial item, when
/// it counted on some day: an operation still active, or one cancelled on a later day than its
/// own, whose change was in force from `changed_on` until the day before `back_on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostChange {
    pub operation_id: Uuid,
    pub target: CostTarget,
    /// The date of the operation.
    pub changed_on: NaiveDate,
    /// The date of the cancellation, after `changed_on`; `None` for an active operation.
    pub back_on: Option<NaiveDate>,
    /// What came off the cost, as in [`CostAdjustment::amount`].
    pub amount: i64,
}

/// An operation recorded with an idempotency key (spec §18, point 50): the same request sent again
/// with that key gets this operation back instead of recording another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyRecord {
    /// What the client sent. Each key names one operation, and each operation has at most one key.
    pub key: Uuid,
    /// Who recorded the operation.
    pub user_id: Uuid,
    /// The SHA-256 of the request, to tell a retry from another request with the same key.
    pub request_hash: [u8; 32],
    pub operation_id: Uuid,
    /// The warnings the operation was answered with, and the ids of the depreciation a disposal
    /// posted first, as JSON. The store does not read it.
    pub warnings_json: String,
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

/// What is left of the goods of one opening line, or one of its serial units still in stock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockLeft {
    /// The line of the opening.
    pub line_no: i32,
    /// The unit, for a serial-tracked product.
    pub serial: Option<String>,
    /// Positive; one for a unit.
    pub quantity: Quantity,
    /// What the whole line, or the unit, cost as it was loaded, before any correction.
    pub loaded_base: i64,
    /// What `quantity` costs now.
    pub cost_base: i64,
}

/// Narrows and pages [`Store::list_operations`](crate::Store::list_operations). Every filter
/// left as `None` matches everything; `from` and `to` are inclusive.
///
/// The list is ordered by date descending, then id descending. `after` continues it past a row
/// and `limit` caps the page, so a caller reads a long list page by page, each page starting
/// after the last row of the previous one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationFilter {
    pub kind: Option<OperationKind>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub status: Option<OperationStatus>,
    pub contact_id: Option<Uuid>,
    /// Only operations that come after this `(date, id)` in the list order: a smaller date, or
    /// the same date and a smaller id. The pair is exclusive and need not belong to an
    /// operation.
    pub after: Option<(NaiveDate, Uuid)>,
    /// The most operations returned. The store applies any value it is given, so the caller
    /// bounds it; the default is [`OperationFilter::DEFAULT_LIMIT`].
    pub limit: u32,
}

impl OperationFilter {
    /// The `limit` of a filter that does not set one.
    pub const DEFAULT_LIMIT: u32 = 500;
}

impl Default for OperationFilter {
    fn default() -> Self {
        OperationFilter {
            kind: None,
            from: None,
            to: None,
            status: None,
            contact_id: None,
            after: None,
            limit: Self::DEFAULT_LIMIT,
        }
    }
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
    fn product_keys_trim_and_fold_case_but_keep_accents() {
        assert_eq!(product_key(" ABC-1\t"), "abc-1");
        assert_eq!(product_key("Cable USB"), product_key("cable usb "));
        assert_eq!(product_key("ÁRBOL"), "árbol");
        assert_eq!(product_key("Árbol"), product_key("árbol"));
        assert_ne!(product_key("cafe"), product_key("café"));
        assert_eq!(product_key("  "), "");
        let once = product_key(" ÁÉÍ x ");
        assert_eq!(product_key(&once), once);
    }

    fn row(n: u128, name: &str, sku: Option<&str>) -> ProductKeyRow {
        ProductKeyRow {
            id: Uuid::from_u128(n),
            sku: sku.map(str::to_owned),
            name: name.to_owned(),
            sku_key: None,
            name_key: None,
        }
    }

    fn texts(fixes: &[ProductKeyFix]) -> Vec<(&str, Option<&str>)> {
        fixes
            .iter()
            .map(|fix| (fix.name.as_str(), fix.sku.as_deref()))
            .collect()
    }

    #[test]
    fn backfill_renames_the_newer_duplicate() {
        let fixes = plan_product_key_backfill(&[row(2, "CABLE", None), row(1, "Cable", None)]);
        assert_eq!(texts(&fixes), [("Cable", None), ("CABLE (2)", None)]);
        assert_eq!(fixes[0].id, Uuid::from_u128(1), "oldest first");
        assert_eq!(fixes[1].name_key, "cable (2)");
        assert_eq!(fixes[1].sku_key, None);
        assert!(!fixes[0].name_renamed && fixes[1].name_renamed);
        assert!(!fixes[0].sku_renamed && !fixes[1].sku_renamed);
    }

    #[test]
    fn backfill_never_renames_a_product_nobody_duplicates() {
        let fixes = plan_product_key_backfill(&[
            row(1, "Cable", Some("abc-1")),
            row(2, "CABLE", Some("ABC-1")),
            row(3, "Cable (2)", Some("ABC-1-2")),
            row(4, "cable ", Some("Abc-1")),
        ]);
        assert_eq!(
            texts(&fixes),
            [
                ("Cable", Some("abc-1")),
                ("CABLE (3)", Some("ABC-1-3")),
                ("Cable (2)", Some("ABC-1-2")),
                ("cable (4)", Some("Abc-1-4")),
            ]
        );
        assert_eq!(fixes[3].name_key, "cable (4)");
        assert_eq!(fixes[3].sku_key.as_deref(), Some("abc-1-4"));
        assert!(fixes[1].name_renamed && fixes[1].sku_renamed);
    }

    #[test]
    fn backfill_leaves_products_with_keys_alone_and_respects_them() {
        let keyed = ProductKeyRow {
            sku_key: Some("abc-1".to_owned()),
            name_key: Some("cable".to_owned()),
            ..row(1, "Cable", Some("ABC-1"))
        };
        let fixes = plan_product_key_backfill(&[keyed, row(2, "CABLE", Some("abc-1"))]);
        assert_eq!(texts(&fixes), [("CABLE (2)", Some("abc-1-2"))]);
    }

    #[test]
    fn backfill_fills_only_the_missing_key_of_a_half_keyed_product() {
        let half = ProductKeyRow {
            name_key: Some("cable".to_owned()),
            ..row(1, "Cable", Some("ABC-1"))
        };
        let fixes = plan_product_key_backfill(&[half]);
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].name_key, "cable");
        assert_eq!(fixes[0].sku_key.as_deref(), Some("abc-1"));
        assert!(!fixes[0].name_renamed && !fixes[0].sku_renamed);
        assert_eq!(plan_product_key_backfill(&[]), Vec::new());
    }

    #[test]
    fn backfill_keeps_accents_apart_and_folds_accented_capitals() {
        let fixes = plan_product_key_backfill(&[
            row(1, "Café", None),
            row(2, "Cafe", None),
            row(3, "Árbol", None),
            row(4, "árbol", None),
        ]);
        assert_eq!(
            texts(&fixes),
            [
                ("Café", None),
                ("Cafe", None),
                ("Árbol", None),
                ("árbol (2)", None)
            ]
        );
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
                "production",
                "cost_correction",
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
    fn only_units_in_stock_or_sold_are_live() {
        let live: Vec<_> = SerialStatus::ALL
            .iter()
            .filter(|status| status.is_live())
            .map(SerialStatus::key)
            .collect();
        assert_eq!(live, ["in_stock", "sold"]);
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
                filter.contact_id,
                filter.after,
                filter.limit
            ),
            (None, None, None, None, None, None, 500)
        );
    }
}
