#![doc = "GridFlow storage contract: the `Store` trait, its row types and a shared test suite."]

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::{AccountRef, IsrConfig, JournalEntry};
use thiserror::Error;
use uuid::Uuid;

#[cfg(feature = "contract")]
pub mod contract;
mod model;
mod report;
pub mod transfer;
mod tx;

pub use model::{
    AdjustmentKind, AssetStatus, BusinessProfile, BusinessSettings, Category, Consumption, Contact,
    ContactKind, CostAdjustment, CostCorrection, CostTarget, DEFAULT_MXN_SERIAL_THRESHOLD,
    DEFAULT_VAT_RATES_BP, Direction, FixedAsset, IdempotencyRecord, InventoryLayer,
    LaterConsumption, ListedOperation, Logo, MoneyAccount, MoneyAccountKind, MoneyMovement,
    NewCategory, NewContact, NewMoneyAccount, NewProduct, NewRecipe, NewUser, OpenItem,
    OpenItemKind, Operation, OperationDetail, OperationFilter, OperationKind, OperationLine,
    OperationStatus, Produced, Product, ProductKeyFix, ProductKeyRow, ProductKind, ProductionRole,
    Recipe, RecipeLine, Role, SerialItem, SerialMovement, SerialStatus, Session, SettlementRow,
    StockLeft, StockRow, User, isr_columns, isr_from_columns, normalize_username,
    plan_product_key_backfill, product_key, vat_rates_column, vat_rates_from_column,
};
pub use report::{
    FixedAssetAt, LayerSums, MoneyMovementRow, OpenItemAt, ReportLine, ReportReader, SerialSums,
    SettledSums, cash_income_of, counted_on, fixed_asset_at, money_flows, month_end, open_item_at,
    sort_account_totals, sort_open_items_at, sort_report_lines, stock_rows, sum_by_day,
    truncate_to,
};
pub use tx::{REVERSED_ENTRY_NOT_FOUND, StoreTx, validate_entry};

/// Why a [`Store`] operation failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum StoreError {
    #[error("not found")]
    NotFound,
    /// A uniqueness rule was violated. The code is a stable machine-readable string such as
    /// `"username_taken"`.
    #[error("conflict: {0}")]
    Conflict(&'static str),
    #[error("already initialized")]
    AlreadyInitialized,
    /// The change would leave the business without an active owner.
    #[error("the change would leave no active owner")]
    LastOwner,
    /// The input is domain-invalid, for example an unbalanced journal entry. The message names
    /// the broken rule and carries no stored data.
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("storage backend error: {0}")]
    Backend(String),
    /// The engine does not offer this feature, named by a stable code such as `"backup"`.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}

/// Persistent storage for GridFlow, implemented once per database engine.
///
/// Each implementation must pass `contract::run_all` (cargo feature `contract`). The contract
/// only compares timestamps at whole-second precision, because engines store them differently.
#[async_trait]
pub trait Store: Send + Sync {
    /// Writes the settings, as given, the first user and the starting `categories` in one
    /// transaction. New installs pass [`BusinessSettings::new`].
    ///
    /// Fails with [`StoreError::AlreadyInitialized`] if any user exists. Of two concurrent calls
    /// on an empty store exactly one succeeds and the other fails with that error. The caller
    /// passes [`Role::Owner`] in `owner.role`. A repeated (level, name) among `categories` fails
    /// with `Conflict("name_taken")` and nothing is written.
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
        categories: Vec<NewCategory>,
    ) -> Result<User, StoreError>;

    /// Starts a write transaction. See [`StoreTx`].
    ///
    /// SQLite: `BEGIN IMMEDIATE`, which takes the database write lock now, so a second writer
    /// waits here (up to the busy timeout). PostgreSQL: `BEGIN` at READ COMMITTED; writers
    /// serialize on the row locks the [`StoreTx`] lock methods take.
    async fn begin(&self) -> Result<Box<dyn StoreTx>, StoreError>;

    /// Opens a read-only snapshot for one report. See [`ReportReader`].
    ///
    /// SQLite: a deferred `BEGIN` on a pooled connection, so the snapshot is fixed by its first
    /// read (with WAL, readers and the writer do not block each other). PostgreSQL: `BEGIN
    /// ISOLATION LEVEL REPEATABLE READ READ ONLY`. Dropping the reader rolls it back.
    ///
    /// The snapshot holds a pooled connection until it is dropped. Never call another method of
    /// the store while one is open in the same task: on a store with a single connection, such
    /// as `SqliteStore::in_memory`, that call waits for the connection forever.
    async fn read_snapshot(&self) -> Result<Box<dyn ReportReader>, StoreError>;

    /// Whether [`Store::initialize`] has succeeded.
    async fn is_initialized(&self) -> Result<bool, StoreError>;

    /// The highest applied migration number.
    async fn schema_version(&self) -> Result<i64, StoreError>;

    /// The business settings, or [`StoreError::NotFound`] before [`Store::initialize`].
    async fn settings(&self) -> Result<BusinessSettings, StoreError>;

    /// Changes the business name, the serial-number threshold, the fiscal year start month, the
    /// tax regime, the report language and/or the VAT rate presets, and returns the settings
    /// after the change.
    ///
    /// `None` leaves a value as it is. For the threshold, `Some(None)` turns the suggestion off
    /// and `Some(Some(n))` sets it. A given `isr` replaces the whole regime setting, rate and
    /// basis included; given `vat_rates_bp` replace the whole list, order included. Checking the
    /// values is the caller's job; a month outside 1..=12, a rate outside 1..=10 000 or a
    /// language other than `es` or `en` is refused by the database as a
    /// [`StoreError::Backend`] and nothing is written. An empty VAT rate list cannot be stored
    /// and is refused as [`StoreError::Invalid`]. [`StoreError::NotFound`] before
    /// [`Store::initialize`].
    async fn update_settings(
        &self,
        business_name: Option<String>,
        serial_threshold: Option<Option<i64>>,
        fiscal_year_start_month: Option<u32>,
        isr: Option<IsrConfig>,
        report_language: Option<String>,
        vat_rates_bp: Option<Vec<u32>>,
    ) -> Result<BusinessSettings, StoreError>;

    /// The business identity printed on reports, or [`StoreError::NotFound`] before
    /// [`Store::initialize`].
    async fn business_profile(&self) -> Result<BusinessProfile, StoreError>;

    /// Replaces the whole business profile and returns it. Checking the values is the caller's
    /// job. [`StoreError::NotFound`] before [`Store::initialize`].
    async fn update_business_profile(
        &self,
        profile: BusinessProfile,
    ) -> Result<BusinessProfile, StoreError>;

    /// The business logo, if one is set. `None` before [`Store::initialize`].
    async fn logo(&self) -> Result<Option<Logo>, StoreError>;

    /// Stores `logo` as given, replacing any previous one, or removes the logo when `None`
    /// (removing a missing logo is not an error). Checking the bytes is the caller's job.
    /// [`StoreError::NotFound`] before [`Store::initialize`], and nothing is written.
    async fn set_logo(&self, logo: Option<Logo>) -> Result<(), StoreError>;

    /// Creates an active user with a normalized username.
    ///
    /// Fails with `Conflict("username_taken")` if the normalized username exists. Rejecting an
    /// empty username is the caller's job.
    async fn create_user(&self, user: NewUser) -> Result<User, StoreError>;

    /// [`StoreError::NotFound`] if there is no such user.
    async fn user_by_id(&self, id: Uuid) -> Result<User, StoreError>;

    /// The user and their password hash, looked up by normalized username.
    async fn credentials_by_username(
        &self,
        username: &str,
    ) -> Result<Option<(User, String)>, StoreError>;

    async fn list_users(&self) -> Result<Vec<User>, StoreError>;

    /// Changes a user's role and/or active flag in one transaction.
    ///
    /// [`StoreError::NotFound`] for an unknown id. Fails with [`StoreError::LastOwner`] if the
    /// result would leave zero active owners, even when two such changes run concurrently.
    /// Whenever the role or the active flag actually changes, all of that user's sessions are
    /// revoked. Restating the current values, or passing both options as `None`, is not a
    /// change: the user is returned as is and no session is touched.
    async fn update_user(
        &self,
        id: Uuid,
        role: Option<Role>,
        active: Option<bool>,
    ) -> Result<User, StoreError>;

    /// Replaces a user's password hash and returns the user, in one transaction.
    ///
    /// Every session of the user is revoked, whatever their state, even the ones created while
    /// the user was inactive, so none of them can come alive if `activate` makes the user active
    /// again. With `activate` the user also becomes active; without it the active flag is left
    /// as it is. Only the hash and the sessions change: the role never does. The caller hashes
    /// the password and checks the password rules. [`StoreError::NotFound`] for an unknown id,
    /// whatever the flag.
    async fn set_password(
        &self,
        id: Uuid,
        password_hash: &str,
        activate: bool,
    ) -> Result<User, StoreError>;

    /// Stores a new session keyed by the hash of its token.
    async fn create_session(
        &self,
        user_id: Uuid,
        token_hash: [u8; 32],
        expires_at: DateTime<Utc>,
        user_agent: Option<String>,
    ) -> Result<Session, StoreError>;

    /// The session and its user, or `None` if the session is unknown, revoked, expired at `now`
    /// or its user is inactive. On a hit the stored `last_seen_at` becomes `now`.
    async fn session_by_token_hash(
        &self,
        token_hash: [u8; 32],
        now: DateTime<Utc>,
    ) -> Result<Option<(Session, User)>, StoreError>;

    /// The sessions of `user_id` that are neither revoked nor expired at `now`.
    async fn list_sessions(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<Session>, StoreError>;

    /// Revokes a session of `user_id`. [`StoreError::NotFound`] if the session is not theirs.
    async fn revoke_session(&self, user_id: Uuid, session_id: Uuid) -> Result<(), StoreError>;

    /// Every session that is neither revoked nor expired at `now`, whoever owns it, with its
    /// user; the most recently seen first, then by id.
    async fn list_all_sessions(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<(Session, User)>, StoreError>;

    /// Revokes a session whoever owns it. [`StoreError::NotFound`] for an unknown id; an already
    /// revoked session stays revoked and succeeds.
    async fn revoke_any_session(&self, session_id: Uuid) -> Result<(), StoreError>;

    /// Creates an active category. `Conflict("name_taken")` if the level already has one with
    /// that name.
    async fn create_category(&self, category: NewCategory) -> Result<Category, StoreError>;

    /// Renames and/or (de)activates a category; `None` leaves a value as it is. The level never
    /// changes. [`StoreError::NotFound`] for an unknown id, `Conflict("name_taken")` if the new
    /// name is taken in the category's level.
    async fn update_category(
        &self,
        id: Uuid,
        name: Option<String>,
        active: Option<bool>,
    ) -> Result<Category, StoreError>;

    /// Every category, inactive ones included, oldest first.
    async fn list_categories(&self) -> Result<Vec<Category>, StoreError>;

    /// Creates an active contact. Contact names need not be unique.
    async fn create_contact(&self, contact: NewContact) -> Result<Contact, StoreError>;

    /// Renames, changes the tax id of and/or (de)activates a contact. `None` leaves a value as
    /// it is; for `tax_id`, `Some(None)` clears it. The kind never changes.
    /// [`StoreError::NotFound`] for an unknown id.
    async fn update_contact(
        &self,
        id: Uuid,
        name: Option<String>,
        tax_id: Option<Option<String>>,
        active: Option<bool>,
    ) -> Result<Contact, StoreError>;

    /// Every contact, inactive ones included, oldest first.
    async fn list_contacts(&self) -> Result<Vec<Contact>, StoreError>;

    /// Creates an active money account. `Conflict("name_taken")` if the name exists.
    async fn create_money_account(
        &self,
        account: NewMoneyAccount,
    ) -> Result<MoneyAccount, StoreError>;

    /// Renames and/or (de)activates a money account; `None` leaves a value as it is. Kind and
    /// currency never change. [`StoreError::NotFound`] for an unknown id,
    /// `Conflict("name_taken")` if the new name exists.
    async fn update_money_account(
        &self,
        id: Uuid,
        name: Option<String>,
        active: Option<bool>,
    ) -> Result<MoneyAccount, StoreError>;

    /// Every money account, inactive ones included, oldest first.
    async fn list_money_accounts(&self) -> Result<Vec<MoneyAccount>, StoreError>;

    /// Creates an active product. SKUs and names are unique by [`product_key`], so `ABC-1` and
    /// ` abc-1 ` are the same SKU and `Árbol` and `árbol` the same name: `Conflict("sku_taken")`
    /// if the SKU exists, `Conflict("name_taken")` if the name does, whichever of the two is
    /// reported when both do. Inactive products keep their SKU and name.
    ///
    /// A service that is serial tracked, or a `revenue_category_id` that names no category, fails
    /// with [`StoreError::Invalid`]. Whether the category is an active `revenue` one is the
    /// caller's job.
    async fn create_product(&self, product: NewProduct) -> Result<Product, StoreError>;

    /// Renames, changes the SKU and revenue category of and/or (de)activates a product. `None`
    /// leaves a value as it is; for `sku` and `revenue_category_id`, `Some(None)` clears it.
    /// Kind, serial tracking and unit never change. [`StoreError::NotFound`] for an unknown id,
    /// `Conflict("sku_taken")` / `Conflict("name_taken")` if another product has the new SKU or
    /// name by [`product_key`] (a product may change the case of its own), and
    /// [`StoreError::Invalid`] if the new revenue category does not exist.
    async fn update_product(
        &self,
        id: Uuid,
        name: Option<String>,
        sku: Option<Option<String>>,
        revenue_category_id: Option<Option<Uuid>>,
        active: Option<bool>,
    ) -> Result<Product, StoreError>;

    /// Every product, inactive ones included, oldest first.
    async fn list_products(&self) -> Result<Vec<Product>, StoreError>;

    /// Posts one entry in its own transaction: [`Store::begin`], then
    /// [`StoreTx::post_journal_entry`], then [`StoreTx::commit`].
    ///
    /// The entry is checked with [`JournalEntry::validate`] first, because its fields are public
    /// and it can be built without `JournalEntry::new`; a broken entry, or one that reverses an
    /// unknown entry, fails with [`StoreError::Invalid`] before anything is written. An id that
    /// already exists is an error and leaves the store unchanged.
    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError>;

    /// [`StoreError::NotFound`] if there is no such entry.
    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError>;

    /// An operation with its lines, settlements, money movements and journal entry.
    /// [`StoreError::NotFound`] if there is no such operation.
    async fn operation_detail(&self, id: Uuid) -> Result<OperationDetail, StoreError>;

    /// What is left of the goods opening `id` loaded, by line number and then serial (compared
    /// byte by byte). Lines used up and units that are not in stock are left out, so a cancelled
    /// or unknown opening has none.
    async fn opening_stock_left(&self, id: Uuid) -> Result<Vec<StockLeft>, StoreError>;

    /// The operations that match `filter`, newest first: by date descending, then id
    /// descending. At most `filter.limit` are returned (500 by default), starting after
    /// `filter.after` when it is set, so a long list is read page by page: each page's
    /// `after` is the `(date, id)` of the last row of the previous one. The store takes any
    /// `limit` as it is: the caller bounds it. Each production order comes with what it made.
    async fn list_operations(
        &self,
        filter: OperationFilter,
    ) -> Result<Vec<ListedOperation>, StoreError>;

    /// The open items of `kind`, each with the date of the operation that created it, by due date
    /// (those without one last) and then id. With `only_open` set, only active items with
    /// something outstanding are returned.
    async fn list_open_items(
        &self,
        kind: OpenItemKind,
        only_open: bool,
    ) -> Result<Vec<(OpenItem, NaiveDate)>, StoreError>;

    /// For every money account, inactive ones included, the sum of its movements' `amount` and
    /// of their `amount_base`, as `(account id, amount, amount_base)`. An account without
    /// movements is `(id, 0, 0)`. Oldest account first.
    async fn money_account_balances(&self) -> Result<Vec<(Uuid, i64, i64)>, StoreError>;

    /// Total debit minus total credit of `account` over entries dated `<= up_to`.
    async fn account_balance(
        &self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError>;

    /// What is in stock, one row per product that has any layer or serial item, by product id.
    /// A product without either is not listed: its stock is implicitly zero.
    ///
    /// For a product that is not serial tracked, `on_hand` and `value_base` sum `qty_remaining`
    /// and `cost_remaining` over its active layers. For a serial-tracked product, `on_hand` is the
    /// number of its `in_stock` items as whole units (one unit is 1000 thousandths) and
    /// `value_base` the sum of their costs. A total that does not fit in an `i64` fails with
    /// [`StoreError::Backend`] instead of wrapping.
    async fn stock(&self) -> Result<Vec<StockRow>, StoreError>;

    /// The serial items of a product, by serial (compared byte by byte) and then by id (units
    /// that share a serial, one after another), optionally only those with `status`. [`StoreError::NotFound`] if there is no such product.
    async fn serial_items_for_product(
        &self,
        product_id: Uuid,
        status: Option<SerialStatus>,
    ) -> Result<Vec<SerialItem>, StoreError>;

    /// Every fixed asset, disposed and cancelled ones included, by ascending id (the order they
    /// were bought in, as ids are time-ordered).
    async fn list_fixed_assets(&self) -> Result<Vec<FixedAsset>, StoreError>;

    /// Writes the recipe of `recipe.product_id`, replacing the whole of any recipe it has, in one
    /// transaction, and returns it. Each line's `line_no` becomes its position in `recipe.lines`,
    /// whatever the given one is, and `updated_at` becomes now.
    ///
    /// Of two concurrent calls for one product both succeed and one of the two recipes is kept
    /// whole, never a mix. An unknown product, input product or user, or a quantity that is not
    /// positive, fails with [`StoreError::Invalid`] and nothing is written. Checking the kinds of
    /// the products, whether they are active and the units is the caller's job.
    async fn put_recipe(&self, recipe: NewRecipe) -> Result<Recipe, StoreError>;

    /// The recipe of a product, lines by `line_no`. [`StoreError::NotFound`] if it has none or
    /// there is no such product.
    async fn recipe(&self, product_id: Uuid) -> Result<Recipe, StoreError>;

    /// Every recipe, by the name of its product and with its lines by `line_no`. Names are
    /// compared by [`product_key`], so without regard to upper/lower case.
    async fn list_recipes(&self) -> Result<Vec<Recipe>, StoreError>;

    /// Deletes the recipe of a product with its lines. [`StoreError::NotFound`] if it has none or
    /// there is no such product.
    async fn delete_recipe(&self, product_id: Uuid) -> Result<(), StoreError>;

    /// Whether [`Store::backup_to`] can copy this engine's database to a file. `false` unless the
    /// engine says otherwise.
    fn supports_backup(&self) -> bool {
        false
    }

    /// Writes a complete copy of the database to `target`, a file that must not exist yet, as
    /// one consistent snapshot even while other connections write. An engine that cannot copy
    /// itself to a file fails with [`StoreError::Unsupported`]`("backup")` and writes nothing.
    async fn backup_to(&self, target: &Path) -> Result<(), StoreError>;

    /// Closes every connection and waits until they are closed, so a database file is released
    /// (on Windows it can then be renamed or deleted). Every later call on this store, or on a
    /// clone of it, fails. An engine with nothing to release keeps the default, which does
    /// nothing.
    async fn close(&self) {}
}

const _: () = {
    fn _store_is_object_safe(_: Arc<dyn Store>) {}
};

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [Role; 3] = [Role::Owner, Role::Bookkeeper, Role::Viewer];

    #[test]
    fn usernames_are_trimmed_and_lowercased() {
        assert_eq!(normalize_username(" Daniel "), "daniel");
        assert_eq!(normalize_username("DANIEL"), "daniel");
        assert_eq!(normalize_username("\tMaría Pérez\n"), "maría pérez");
        assert_eq!(normalize_username("   "), "");
        assert_eq!(normalize_username("daniel"), "daniel");
    }

    #[test]
    fn normalization_is_idempotent() {
        for raw in [" Daniel ", "ÁÉÍ", "a b", ""] {
            let once = normalize_username(raw);
            assert_eq!(normalize_username(&once), once);
        }
    }

    #[test]
    fn role_names_are_stable() {
        assert_eq!(Role::Owner.as_str(), "owner");
        assert_eq!(Role::Bookkeeper.as_str(), "bookkeeper");
        assert_eq!(Role::Viewer.as_str(), "viewer");
    }

    #[test]
    fn roles_round_trip_through_their_names() {
        for role in ROLES {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
    }

    #[test]
    fn role_parse_accepts_only_exact_lowercase_names() {
        for bad in [
            "",
            "Owner",
            "OWNER",
            " owner",
            "owner ",
            "admin",
            "book keeper",
        ] {
            assert_eq!(Role::parse(bad), None, "{bad:?} must not parse");
        }
    }

    #[test]
    fn role_serde_form_equals_its_name() {
        for role in ROLES {
            let json = serde_json::to_string(&role).unwrap();
            assert_eq!(json, format!("\"{}\"", role.as_str()));
            assert_eq!(serde_json::from_str::<Role>(&json).unwrap(), role);
        }
    }

    #[test]
    fn rows_serialize_for_the_api_without_secrets() {
        let user = User {
            id: Uuid::from_u128(1),
            username: "daniel".into(),
            display_name: "Daniel".into(),
            role: Role::Bookkeeper,
            active: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap(),
        };
        let json = serde_json::to_value(&user).unwrap();
        assert_eq!(json["role"], "bookkeeper");
        assert_eq!(json["username"], "daniel");
        assert!(json.get("password_hash").is_none());
        let mut settings = BusinessSettings::new(
            "Acme".into(),
            gridflow_core::Currency::parse("MXN").unwrap(),
        );
        settings.closed_through = NaiveDate::from_ymd_opt(2027, 1, 31);
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["base_currency"], "MXN");
        assert_eq!(json["closed_through"], "2027-01-31");
        assert_eq!(json["serial_threshold"], 5_000_000);
    }

    #[test]
    fn new_installs_suggest_serials_only_in_mxn() {
        let currency = |code| gridflow_core::Currency::parse(code).unwrap();
        let mxn = BusinessSettings::new("Acme".into(), currency("MXN"));
        assert_eq!(mxn.serial_threshold, Some(DEFAULT_MXN_SERIAL_THRESHOLD));
        assert_eq!(mxn.closed_through, None);
        let usd = BusinessSettings::new("Acme".into(), currency("USD"));
        assert_eq!(usd.serial_threshold, None);
        assert_eq!(usd.closed_through, None);
    }

    #[test]
    fn new_installs_start_in_january_without_a_regime_in_spanish() {
        let settings = BusinessSettings::new(
            "Acme".into(),
            gridflow_core::Currency::parse("MXN").unwrap(),
        );
        assert_eq!(settings.fiscal_year_start_month, 1);
        assert_eq!(settings.isr.regime, gridflow_core::TaxRegime::None);
        assert_eq!(settings.isr.rate_bp, None);
        assert_eq!(settings.isr.basis, None);
        assert_eq!(settings.report_language, "es");
    }

    #[test]
    fn isr_columns_round_trip_and_corrupt_rows_are_named() {
        use gridflow_core::{IsrBasis, IsrConfig, TaxRegime};
        for isr in [
            IsrConfig {
                regime: TaxRegime::None,
                rate_bp: None,
                basis: None,
            },
            IsrConfig {
                regime: TaxRegime::PersonaMoralGeneral,
                rate_bp: Some(3000),
                basis: Some(IsrBasis::OperatingProfit),
            },
            IsrConfig {
                regime: TaxRegime::Custom,
                rate_bp: Some(1),
                basis: Some(IsrBasis::Income),
            },
        ] {
            let (regime, rate_bp, basis) = isr_columns(&isr);
            assert_eq!(
                isr_from_columns(regime, rate_bp.map(i64::from), basis),
                Ok(isr)
            );
        }
        assert_eq!(
            isr_from_columns("resico", None, None),
            Err("unknown tax regime \"resico\"".to_owned())
        );
        assert_eq!(
            isr_from_columns("custom", Some(-1), Some("income")),
            Err("tax rate -1 is out of range".to_owned())
        );
        assert_eq!(
            isr_from_columns("custom", Some(5), Some("revenue")),
            Err("unknown tax basis \"revenue\"".to_owned())
        );
    }

    #[test]
    fn vat_rates_column_round_trips_and_malformed_values_are_named() {
        assert_eq!(vat_rates_column(&[1600, 800, 0]), "1600,800,0");
        for rates in [vec![0], vec![800, 1600], vec![10_000, 1, 0]] {
            assert_eq!(vat_rates_from_column(&vat_rates_column(&rates)), Ok(rates));
        }
        assert_eq!(vat_rates_from_column("1600,800,0"), Ok(vec![1600, 800, 0]));
        for malformed in [
            "",
            ",",
            "1600,",
            ",1600",
            "1600,,0",
            " 1600",
            "1600 ,0",
            "+1600",
            "-1",
            "16.00",
            "abc",
            "4294967296",
        ] {
            assert!(
                vat_rates_from_column(malformed).is_err(),
                "{malformed:?} is malformed"
            );
        }
        assert_eq!(
            vat_rates_from_column("1600,x"),
            Err("rate \"x\" is not a whole number of basis points".to_owned())
        );
        assert_eq!(
            vat_rates_from_column(""),
            Err("the list holds no rate".to_owned())
        );
    }

    #[test]
    fn new_installs_offer_16_8_and_0_percent_vat() {
        let settings = BusinessSettings::new(
            "Acme".into(),
            gridflow_core::Currency::parse("USD").unwrap(),
        );
        assert_eq!(settings.vat_rates_bp, vec![1600, 800, 0]);
    }

    #[test]
    fn conflict_codes_are_comparable() {
        assert_eq!(
            StoreError::Conflict("username_taken"),
            StoreError::Conflict("username_taken")
        );
        assert_ne!(StoreError::NotFound, StoreError::LastOwner);
        assert_eq!(
            StoreError::Invalid("x".to_owned()),
            StoreError::Invalid("x".to_owned())
        );
        assert_ne!(
            StoreError::Invalid("x".to_owned()),
            StoreError::Backend("x".to_owned())
        );
    }

    #[test]
    fn invalid_names_the_rule_it_broke() {
        assert_eq!(
            StoreError::Invalid("a journal entry needs at least two lines".to_owned()).to_string(),
            "invalid input: a journal entry needs at least two lines"
        );
    }

    #[test]
    fn unsupported_names_the_feature() {
        assert_eq!(
            StoreError::Unsupported("backup").to_string(),
            "unsupported: backup"
        );
    }
}
