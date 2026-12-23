#![doc = "SQLite implementation of the GridFlow storage contract."]

mod assets;
pub mod backup;
mod idempotency;
mod inventory;
mod keys;
mod operations;
mod recipes;
mod report;
pub mod transfer;
mod tx;

use std::fmt::Display;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, SubsecRound, Utc};
use gridflow_core::{
    AccountRef, CategoryLevel, Currency, IsrConfig, JournalEntry, JournalLine, SystemAccount,
};
use gridflow_store::{
    BusinessProfile, BusinessSettings, Category, Contact, ContactKind, FixedAsset, ListedOperation,
    Logo, MoneyAccount, MoneyAccountKind, NewCategory, NewContact, NewMoneyAccount, NewProduct,
    NewRecipe, NewUser, OpenItem, OpenItemKind, OperationDetail, OperationFilter, Product,
    ProductKind, Recipe, ReportReader, Role, SerialItem, SerialStatus, Session, StockLeft,
    StockRow, Store, StoreError, StoreTx, User, isr_columns, isr_from_columns, normalize_username,
    product_key, vat_rates_column, vat_rates_from_column,
};
use sqlx::error::ErrorKind;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Executor, Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::report::SqliteReader;
use crate::tx::SqliteTx;

static MIGRATOR: Migrator = sqlx::migrate!();

/// The version of the newest embedded migration: the schema version a database has once this
/// build has opened it.
pub const LATEST_SCHEMA_VERSION: i64 = 13;

/// Timestamps are stored as fixed-width UTC text, so text order is chronological order and SQL
/// can compare them directly.
const TIMESTAMP_FORMAT: &str = gridflow_store::transfer::TIMESTAMP_TEXT_FORMAT;
const DATE_FORMAT: &str = gridflow_store::transfer::DATE_TEXT_FORMAT;
/// The fixed width only holds for four-digit years.
const MAX_YEAR: i32 = 9999;

/// The desktop app's local mode has one user: two connections (one can write while the other
/// reads) are enough. Measured in Phase 4, Task 33 (D9): with the page cache below, about 1 MB
/// less idle memory than sqlx's default of 10 connections, and less after heavy use. A third
/// query that runs while both connections are busy waits for one to be free, up to sqlx's 30 s
/// acquire timeout, and fails after that.
const LOCAL_MAX_CONNECTIONS: u32 = 2;
/// SQLite's page cache per connection in local mode, in KiB as `PRAGMA cache_size` takes it (a
/// negative number); SQLite's default is 2 000 KiB.
const LOCAL_CACHE_SIZE: &str = "-512";

/// The SQLite implementation of [`Store`].
#[derive(Debug, Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
}

impl SqliteStore {
    /// Opens (creating it if missing) the database file at `url`, enables foreign keys and WAL,
    /// and applies the embedded migrations. An existing file with pending migrations is copied to
    /// a `.backup-v<version>-<timestamp>.db` file next to it first (see [`backup`]).
    ///
    /// A database that a newer GridFlow has migrated past [`LATEST_SCHEMA_VERSION`] is refused
    /// with [`StoreError::Conflict`]`("database_too_new")` before anything is written to it.
    pub async fn connect(url: &str) -> Result<SqliteStore, StoreError> {
        let options = SqliteConnectOptions::from_str(url).map_err(backend)?;
        SqliteStore::open(options, true, false).await
    }

    /// Opens the database file at `url` as [`SqliteStore::connect`] does, but never creates it:
    /// a file that does not exist is [`StoreError::NotFound`] and is left uncreated. For tools,
    /// such as a password reset, that must act on an existing database only.
    pub async fn connect_existing(url: &str) -> Result<SqliteStore, StoreError> {
        let options = SqliteConnectOptions::from_str(url).map_err(backend)?;
        SqliteStore::open(options, false, false).await
    }

    /// Opens (creating it if missing) the database file at `path` exactly as
    /// [`SqliteStore::connect`] does, with the same pragmas, pre-migration backup, migrations and
    /// refusal of a newer database. The path is never written into a URL, so spaces, accents and
    /// `?` or `#` in it are safe. For the desktop app's local mode, so with a smaller pool and
    /// page cache ([`LOCAL_MAX_CONNECTIONS`], [`LOCAL_CACHE_SIZE`]).
    pub async fn open_file(path: &Path) -> Result<SqliteStore, StoreError> {
        SqliteStore::open(SqliteConnectOptions::new().filename(path), true, true).await
    }

    /// Opens the existing database file at `path` read-only, with foreign keys on: no migration
    /// runs, no backup is made and nothing can be written. A file that does not exist is
    /// [`StoreError::NotFound`]. For tools that must read a database exactly as it is, such as
    /// the move to PostgreSQL.
    pub async fn open_read_only(path: &Path) -> Result<SqliteStore, StoreError> {
        if !path.is_file() {
            return Err(StoreError::NotFound);
        }
        let options = file_options(SqliteConnectOptions::new().filename(path), Access::ReadOnly);
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .map_err(backend)?;
        Ok(SqliteStore { pool })
    }

    async fn open(
        options: SqliteConnectOptions,
        create: bool,
        local: bool,
    ) -> Result<SqliteStore, StoreError> {
        let filename = options.get_filename().to_owned();
        if filename.is_file() {
            // Before any write pragma: switching a rollback-mode file to WAL already rewrites
            // its header, and a refused file must stay byte for byte as it was.
            refuse_newer_schema(options.clone()).await?;
        } else if !create {
            return Err(StoreError::NotFound);
        }
        let mut options = file_options(options, Access::Write { create });
        let mut pool = SqlitePoolOptions::new();
        if local {
            options = options.pragma("cache_size", LOCAL_CACHE_SIZE);
            pool = pool.max_connections(LOCAL_MAX_CONNECTIONS);
        }
        let pool = pool.connect_with(options).await.map_err(backend)?;
        let prepared = async {
            backup::backup_before_migrating(&pool, &filename).await?;
            migrate(&pool).await
        }
        .await;
        if let Err(error) = prepared {
            pool.close().await;
            return Err(error);
        }
        Ok(SqliteStore { pool })
    }

    /// A private in-memory database on a single connection, for tests.
    ///
    /// With one connection an open [`StoreTx`] holds the whole database: any other call on the
    /// same store waits until that transaction commits or is dropped.
    pub async fn in_memory() -> Result<SqliteStore, StoreError> {
        // SQLite's own `:memory:` name, not sqlx's `sqlite::memory:` URL: that one opens with
        // `SQLITE_OPEN_MEMORY`, which `VACUUM INTO` passes on to its target, so a backup of the
        // store would be written to memory instead of to the file (see `Store::backup_to`).
        let options = SqliteConnectOptions::new()
            .filename(":memory:")
            .foreign_keys(true);
        // The database lives and dies with its only connection, so that connection must never be
        // recycled.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await
            .map_err(backend)?;
        SqliteStore::migrated(pool).await
    }

    async fn migrated(pool: SqlitePool) -> Result<SqliteStore, StoreError> {
        migrate(&pool).await?;
        Ok(SqliteStore { pool })
    }

    /// Starts a write transaction that takes the database write lock immediately, so a
    /// check-then-write sequence cannot interleave with another writer.
    async fn begin_write(&self) -> Result<Transaction<'static, Sqlite>, StoreError> {
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(backend)
    }
}

/// How a database file is opened.
#[derive(Clone, Copy)]
enum Access {
    /// Read-only: never created, migrated or written.
    ReadOnly,
    /// Read-write but never created, and with no journal-mode pragma, so opening it changes
    /// nothing: a rollback-mode file stays rollback-mode, and the last connection to a WAL file
    /// removes the `-wal` and `-shm` files when it closes (a read-only connection cannot, and
    /// would leave them behind). For looking at a file before deciding to open it for real.
    Inspect,
    /// Read-write in WAL mode, creating the file when `create` is set.
    Write { create: bool },
}

/// The pragmas every file-backed store uses, whatever names the file: foreign keys on and a 5 s
/// busy timeout, plus WAL for a store that writes (never for [`Access::Inspect`]).
fn file_options(options: SqliteConnectOptions, access: Access) -> SqliteConnectOptions {
    let options = options
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    match access {
        Access::ReadOnly => options.read_only(true),
        Access::Inspect => options.create_if_missing(false),
        Access::Write { create } => options
            .create_if_missing(create)
            .journal_mode(SqliteJournalMode::Wal),
    }
}

/// Applies the embedded migrations, then fills in product keys older rows lack.
async fn migrate(pool: &SqlitePool) -> Result<(), StoreError> {
    MIGRATOR
        .run(pool)
        .await
        .map_err(|error| StoreError::Backend(error.to_string()))?;
    keys::backfill_product_keys(pool).await
}

/// Fails with [`StoreError::Conflict`]`("database_too_new")` when the existing database file
/// behind `options` has a migration applied that is newer than [`LATEST_SCHEMA_VERSION`]: a newer
/// GridFlow wrote it, and this build must neither migrate nor back it up.
///
/// Reads through its own connection with no journal-mode pragma ([`Access::Inspect`]), closed
/// before this returns, so the file and its directory are left exactly as they were.
async fn refuse_newer_schema(options: SqliteConnectOptions) -> Result<(), StoreError> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(file_options(options, Access::Inspect))
        .await
        .map_err(backend)?;
    let highest = backup::highest_applied_version(&pool).await;
    pool.close().await;
    match highest? {
        Some(version) if version > LATEST_SCHEMA_VERSION => {
            Err(StoreError::Conflict("database_too_new"))
        }
        _ => Ok(()),
    }
}

fn backend(error: sqlx::Error) -> StoreError {
    StoreError::Backend(error.to_string())
}

fn corrupt(what: &str, value: &str, reason: impl Display) -> StoreError {
    StoreError::Backend(format!("stored {what} {value:?} is invalid: {reason}"))
}

fn is_violation(error: &sqlx::Error, kind: ErrorKind) -> bool {
    matches!(error, sqlx::Error::Database(db_error) if db_error.kind() == kind)
}

fn check_year(year: i32) -> Result<(), StoreError> {
    if (0..=MAX_YEAR).contains(&year) {
        Ok(())
    } else {
        Err(StoreError::Backend(format!(
            "year {year} is outside the storable range 0..={MAX_YEAR}"
        )))
    }
}

/// The current time at the precision the database keeps.
fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(6)
}

fn encode_timestamp(value: DateTime<Utc>) -> Result<String, StoreError> {
    check_year(value.year())?;
    Ok(value.trunc_subsecs(6).format(TIMESTAMP_FORMAT).to_string())
}

fn decode_timestamp(text: &str) -> Result<DateTime<Utc>, StoreError> {
    NaiveDateTime::parse_from_str(text, TIMESTAMP_FORMAT)
        .map(|naive| naive.and_utc())
        .map_err(|error| corrupt("timestamp", text, error))
}

fn encode_date(value: NaiveDate) -> Result<String, StoreError> {
    check_year(value.year())?;
    Ok(value.format(DATE_FORMAT).to_string())
}

fn decode_date(text: &str) -> Result<NaiveDate, StoreError> {
    NaiveDate::parse_from_str(text, DATE_FORMAT).map_err(|error| corrupt("date", text, error))
}

fn encode_account(account: &AccountRef) -> (&'static str, String) {
    match account {
        AccountRef::System(system) => ("system", system.key().to_owned()),
        AccountRef::Money(id) => ("money", id.hyphenated().to_string()),
    }
}

fn decode_account(kind: &str, key: &str) -> Result<AccountRef, StoreError> {
    match kind {
        "system" => SystemAccount::from_key(key)
            .map(AccountRef::System)
            .ok_or_else(|| corrupt("system account", key, "unknown key")),
        "money" => Uuid::parse_str(key)
            .map(AccountRef::Money)
            .map_err(|error| corrupt("money account", key, error)),
        _ => Err(corrupt("account kind", kind, "unknown kind")),
    }
}

struct UserRow {
    id: Hyphenated,
    username: String,
    display_name: String,
    role: String,
    active: bool,
    created_at: String,
}

impl UserRow {
    fn into_user(self) -> Result<User, StoreError> {
        Ok(User {
            id: self.id.into_uuid(),
            username: self.username,
            display_name: self.display_name,
            role: Role::parse(&self.role)
                .ok_or_else(|| corrupt("role", &self.role, "unknown role"))?,
            active: self.active,
            created_at: decode_timestamp(&self.created_at)?,
        })
    }
}

struct SessionRow {
    id: Hyphenated,
    user_id: Hyphenated,
    created_at: String,
    expires_at: String,
    last_seen_at: String,
    user_agent: Option<String>,
}

impl SessionRow {
    fn into_session(self) -> Result<Session, StoreError> {
        Ok(Session {
            id: self.id.into_uuid(),
            user_id: self.user_id.into_uuid(),
            created_at: decode_timestamp(&self.created_at)?,
            expires_at: decode_timestamp(&self.expires_at)?,
            last_seen_at: decode_timestamp(&self.last_seen_at)?,
            user_agent: self.user_agent,
        })
    }
}

async fn fetch_user<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<User, StoreError> {
    sqlx::query_as!(
        UserRow,
        r#"SELECT id AS "id!: Hyphenated", username AS "username!", display_name AS "display_name!",
                  role AS "role!", active AS "active!: bool", created_at AS "created_at!"
           FROM users WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_user()
}

async fn fetch_settings<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
) -> Result<BusinessSettings, StoreError> {
    let row = sqlx::query!(
        r#"SELECT business_name AS "business_name!", base_currency AS "base_currency!",
                  closed_through AS "closed_through?", serial_threshold AS "serial_threshold?: i64",
                  fiscal_year_start_month AS "fiscal_year_start_month!: i64",
                  tax_regime AS "tax_regime!", isr_rate_bp AS "isr_rate_bp?: i64",
                  isr_basis AS "isr_basis?", report_language AS "report_language!",
                  vat_rates_bp AS "vat_rates_bp!"
           FROM settings WHERE id = 1"#
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?;
    let base_currency = Currency::parse(&row.base_currency)
        .map_err(|error| corrupt("currency", &row.base_currency, error))?;
    let fiscal_year_start_month = u32::try_from(row.fiscal_year_start_month).map_err(|error| {
        corrupt(
            "fiscal year start month",
            &row.fiscal_year_start_month.to_string(),
            error,
        )
    })?;
    let isr = isr_from_columns(&row.tax_regime, row.isr_rate_bp, row.isr_basis.as_deref())
        .map_err(|reason| corrupt("tax regime", &row.tax_regime, reason))?;
    let vat_rates_bp = vat_rates_from_column(&row.vat_rates_bp)
        .map_err(|reason| corrupt("VAT rates", &row.vat_rates_bp, reason))?;
    Ok(BusinessSettings {
        business_name: row.business_name,
        base_currency,
        closed_through: row.closed_through.as_deref().map(decode_date).transpose()?,
        serial_threshold: row.serial_threshold,
        fiscal_year_start_month,
        isr,
        report_language: row.report_language,
        vat_rates_bp,
    })
}

/// Inserts an active user with a normalized username. The only user-chosen unique value is the
/// username, so a unique violation means it is taken.
async fn insert_user(conn: &mut SqliteConnection, user: &NewUser) -> Result<User, StoreError> {
    let id = Uuid::now_v7();
    let username = normalize_username(&user.username);
    let created_at = now();
    let created_text = encode_timestamp(created_at)?;
    sqlx::query!(
        "INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
         VALUES (?, ?, ?, ?, ?, 1, ?)",
        id.hyphenated(),
        username,
        user.display_name,
        user.password_hash,
        user.role.as_str(),
        created_text
    )
    .execute(conn)
    .await
    .map_err(|error| {
        if is_violation(&error, ErrorKind::UniqueViolation) {
            StoreError::Conflict("username_taken")
        } else {
            backend(error)
        }
    })?;
    Ok(User {
        id,
        username,
        display_name: user.display_name.clone(),
        role: user.role,
        active: true,
        created_at,
    })
}

/// Maps a unique violation to `Conflict(code)`; every other failure is a backend error.
fn conflict_on_unique(code: &'static str) -> impl Fn(sqlx::Error) -> StoreError {
    move |error| {
        if is_violation(&error, ErrorKind::UniqueViolation) {
            StoreError::Conflict(code)
        } else {
            backend(error)
        }
    }
}

/// A product write can break the unique SKU or name (compared without regard to case), its
/// revenue category reference or the rule that a service is never serial tracked. When both the
/// SKU and the name are taken, either conflict may be the one reported.
fn product_write_error(error: sqlx::Error) -> StoreError {
    if is_violation(&error, ErrorKind::UniqueViolation) {
        let on_name = matches!(
            &error,
            sqlx::Error::Database(db_error) if db_error.message().ends_with("products.name_key")
        );
        StoreError::Conflict(if on_name { "name_taken" } else { "sku_taken" })
    } else if is_violation(&error, ErrorKind::ForeignKeyViolation) {
        StoreError::Invalid("revenue_category_id does not name a category".to_owned())
    } else if is_violation(&error, ErrorKind::CheckViolation) {
        StoreError::Invalid("a service cannot be serial tracked".to_owned())
    } else {
        backend(error)
    }
}

struct CategoryRow {
    id: Hyphenated,
    name: String,
    level: String,
    active: bool,
}

impl CategoryRow {
    fn into_category(self) -> Result<Category, StoreError> {
        Ok(Category {
            id: self.id.into_uuid(),
            name: self.name,
            level: CategoryLevel::from_key(&self.level)
                .ok_or_else(|| corrupt("category level", &self.level, "unknown level"))?,
            active: self.active,
        })
    }
}

struct ContactRow {
    id: Hyphenated,
    name: String,
    kind: String,
    tax_id: Option<String>,
    active: bool,
}

impl ContactRow {
    fn into_contact(self) -> Result<Contact, StoreError> {
        Ok(Contact {
            id: self.id.into_uuid(),
            name: self.name,
            kind: ContactKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("contact kind", &self.kind, "unknown kind"))?,
            tax_id: self.tax_id,
            active: self.active,
        })
    }
}

struct MoneyAccountRow {
    id: Hyphenated,
    name: String,
    kind: String,
    currency: String,
    active: bool,
}

impl MoneyAccountRow {
    fn into_money_account(self) -> Result<MoneyAccount, StoreError> {
        Ok(MoneyAccount {
            id: self.id.into_uuid(),
            name: self.name,
            kind: MoneyAccountKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("money account kind", &self.kind, "unknown kind"))?,
            currency: Currency::parse(&self.currency)
                .map_err(|error| corrupt("currency", &self.currency, error))?,
            active: self.active,
        })
    }
}

struct ProductRow {
    id: Hyphenated,
    sku: Option<String>,
    name: String,
    kind: String,
    serial_tracked: bool,
    unit: String,
    revenue_category_id: Option<Hyphenated>,
    active: bool,
}

impl ProductRow {
    fn into_product(self) -> Result<Product, StoreError> {
        Ok(Product {
            id: self.id.into_uuid(),
            sku: self.sku,
            name: self.name,
            kind: ProductKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("product kind", &self.kind, "unknown kind"))?,
            serial_tracked: self.serial_tracked,
            unit: self.unit,
            revenue_category_id: self.revenue_category_id.map(Hyphenated::into_uuid),
            active: self.active,
        })
    }
}

pub(crate) async fn fetch_journal_entry(
    conn: &mut SqliteConnection,
    id: Uuid,
) -> Result<JournalEntry, StoreError> {
    let header = sqlx::query!(
        r#"SELECT entry_date AS "entry_date!", memo AS "memo!",
                  reverses_id AS "reverses_id?: Hyphenated"
           FROM journal_entries WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?;
    let lines = sqlx::query!(
        r#"SELECT account_kind AS "account_kind!", account_key AS "account_key!",
                  debit AS "debit!: i64", credit AS "credit!: i64",
                  category_id AS "category_id?: Hyphenated"
           FROM journal_lines WHERE entry_id = ? ORDER BY line_no"#,
        id.hyphenated()
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(JournalLine {
            account: decode_account(&row.account_kind, &row.account_key)?,
            debit: row.debit,
            credit: row.credit,
            category_id: row.category_id.map(Hyphenated::into_uuid),
        })
    })
    .collect::<Result<Vec<_>, StoreError>>()?;
    Ok(JournalEntry {
        id,
        date: decode_date(&header.entry_date)?,
        memo: header.memo,
        reverses: header.reverses_id.map(Hyphenated::into_uuid),
        lines,
    })
}

pub(crate) async fn fetch_category<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<Category, StoreError> {
    sqlx::query_as!(
        CategoryRow,
        r#"SELECT id AS "id!: Hyphenated", name AS "name!", level AS "level!",
                  active AS "active!: bool"
           FROM categories WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_category()
}

pub(crate) async fn fetch_contact<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<Contact, StoreError> {
    sqlx::query_as!(
        ContactRow,
        r#"SELECT id AS "id!: Hyphenated", name AS "name!", kind AS "kind!", tax_id AS "tax_id?",
                  active AS "active!: bool"
           FROM contacts WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_contact()
}

pub(crate) async fn fetch_money_account<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<MoneyAccount, StoreError> {
    sqlx::query_as!(
        MoneyAccountRow,
        r#"SELECT id AS "id!: Hyphenated", name AS "name!", kind AS "kind!",
                  currency AS "currency!", active AS "active!: bool"
           FROM money_accounts WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_money_account()
}

pub(crate) async fn fetch_product<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<Product, StoreError> {
    sqlx::query_as!(
        ProductRow,
        r#"SELECT id AS "id!: Hyphenated", sku AS "sku?", name AS "name!", kind AS "kind!",
                  serial_tracked AS "serial_tracked!: bool", unit AS "unit!",
                  revenue_category_id AS "revenue_category_id?: Hyphenated",
                  active AS "active!: bool"
           FROM products WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_product()
}

/// Inserts an active category. The only user-chosen unique value is the name within its level.
async fn insert_category(
    conn: &mut SqliteConnection,
    category: &NewCategory,
) -> Result<Category, StoreError> {
    let id = Uuid::now_v7();
    let created_at = encode_timestamp(now())?;
    sqlx::query!(
        "INSERT INTO categories (id, name, level, active, created_at) VALUES (?, ?, ?, 1, ?)",
        id.hyphenated(),
        category.name,
        category.level.key(),
        created_at
    )
    .execute(conn)
    .await
    .map_err(conflict_on_unique("name_taken"))?;
    Ok(Category {
        id,
        name: category.name.clone(),
        level: category.level,
        active: true,
    })
}

#[async_trait]
impl Store for SqliteStore {
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
        categories: Vec<NewCategory>,
    ) -> Result<User, StoreError> {
        let mut tx = self.begin_write().await?;
        let has_users =
            sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "has_users!: bool""#)
                .fetch_one(&mut *tx)
                .await
                .map_err(backend)?;
        if has_users {
            return Err(StoreError::AlreadyInitialized);
        }
        let closed_through = settings.closed_through.map(encode_date).transpose()?;
        let (tax_regime, isr_rate_bp, isr_basis) = isr_columns(&settings.isr);
        let isr_rate_bp = isr_rate_bp.map(i64::from);
        let fiscal_year_start_month = i64::from(settings.fiscal_year_start_month);
        let vat_rates_bp = vat_rates_column(&settings.vat_rates_bp);
        sqlx::query!(
            "INSERT INTO settings (id, business_name, base_currency, closed_through, serial_threshold,
                                   fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis,
                                   report_language, vat_rates_bp)
             VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            settings.business_name,
            settings.base_currency.code(),
            closed_through,
            settings.serial_threshold,
            fiscal_year_start_month,
            tax_regime,
            isr_rate_bp,
            isr_basis,
            settings.report_language,
            vat_rates_bp
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        sqlx::query!("INSERT INTO business_profile (id) VALUES (1)")
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
        let user = insert_user(&mut tx, &owner).await?;
        for category in &categories {
            insert_category(&mut tx, category).await?;
        }
        tx.commit().await.map_err(backend)?;
        Ok(user)
    }

    async fn begin(&self) -> Result<Box<dyn StoreTx>, StoreError> {
        Ok(Box::new(SqliteTx {
            tx: self.begin_write().await?,
        }))
    }

    async fn read_snapshot(&self) -> Result<Box<dyn ReportReader>, StoreError> {
        // A deferred BEGIN takes no lock until the first read, which fixes the WAL snapshot.
        let tx = self.pool.begin_with("BEGIN").await.map_err(backend)?;
        Ok(Box::new(SqliteReader { tx }))
    }

    async fn is_initialized(&self) -> Result<bool, StoreError> {
        sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "has_users!: bool""#)
            .fetch_one(&self.pool)
            .await
            .map_err(backend)
    }

    async fn schema_version(&self) -> Result<i64, StoreError> {
        sqlx::query_scalar!(
            r#"SELECT COALESCE(MAX(version), 0) AS "version!: i64" FROM _sqlx_migrations WHERE success = 1"#
        )
        .fetch_one(&self.pool)
        .await
        .map_err(backend)
    }

    async fn settings(&self) -> Result<BusinessSettings, StoreError> {
        fetch_settings(&self.pool).await
    }

    async fn create_user(&self, user: NewUser) -> Result<User, StoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend)?;
        insert_user(&mut conn, &user).await
    }

    async fn user_by_id(&self, id: Uuid) -> Result<User, StoreError> {
        fetch_user(&self.pool, id).await
    }

    async fn credentials_by_username(
        &self,
        username: &str,
    ) -> Result<Option<(User, String)>, StoreError> {
        let username = normalize_username(username);
        let Some(row) = sqlx::query!(
            r#"SELECT id AS "id!: Hyphenated", username AS "username!", display_name AS "display_name!",
                      role AS "role!", active AS "active!: bool", created_at AS "created_at!",
                      password_hash AS "password_hash!"
               FROM users WHERE username = ?"#,
            username
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        else {
            return Ok(None);
        };
        let user = UserRow {
            id: row.id,
            username: row.username,
            display_name: row.display_name,
            role: row.role,
            active: row.active,
            created_at: row.created_at,
        }
        .into_user()?;
        Ok(Some((user, row.password_hash)))
    }

    async fn list_users(&self) -> Result<Vec<User>, StoreError> {
        sqlx::query_as!(
            UserRow,
            r#"SELECT id AS "id!: Hyphenated", username AS "username!", display_name AS "display_name!",
                      role AS "role!", active AS "active!: bool", created_at AS "created_at!"
               FROM users ORDER BY created_at, id"#
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(UserRow::into_user)
        .collect()
    }

    async fn update_user(
        &self,
        id: Uuid,
        role: Option<Role>,
        active: Option<bool>,
    ) -> Result<User, StoreError> {
        let mut tx = self.begin_write().await?;
        let current = fetch_user(&mut *tx, id).await?;
        let new_role = role.unwrap_or(current.role);
        let new_active = active.unwrap_or(current.active);
        if new_role == current.role && new_active == current.active {
            return Ok(current);
        }

        let was_active_owner = current.role == Role::Owner && current.active;
        let stays_active_owner = new_role == Role::Owner && new_active;
        if was_active_owner && !stays_active_owner {
            let other_owners = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "other_owners!: i64"
                   FROM users WHERE role = 'owner' AND active = 1 AND id <> ?"#,
                id.hyphenated()
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(backend)?;
            if other_owners == 0 {
                return Err(StoreError::LastOwner);
            }
        }

        sqlx::query!(
            "UPDATE users SET role = ?, active = ? WHERE id = ?",
            new_role.as_str(),
            new_active,
            id.hyphenated()
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        let revoked_at = encode_timestamp(now())?;
        sqlx::query!(
            "UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            revoked_at,
            id.hyphenated()
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        tx.commit().await.map_err(backend)?;
        Ok(User {
            role: new_role,
            active: new_active,
            ..current
        })
    }

    async fn set_password(
        &self,
        id: Uuid,
        password_hash: &str,
        activate: bool,
    ) -> Result<User, StoreError> {
        let mut tx = self.begin_write().await?;
        let current = fetch_user(&mut *tx, id).await?;
        let active = current.active || activate;
        sqlx::query!(
            "UPDATE users SET password_hash = ?, active = ? WHERE id = ?",
            password_hash,
            active,
            id.hyphenated()
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        let revoked_at = encode_timestamp(now())?;
        sqlx::query!(
            "UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            revoked_at,
            id.hyphenated()
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        tx.commit().await.map_err(backend)?;
        Ok(User { active, ..current })
    }

    async fn create_session(
        &self,
        user_id: Uuid,
        token_hash: [u8; 32],
        expires_at: DateTime<Utc>,
        user_agent: Option<String>,
    ) -> Result<Session, StoreError> {
        let id = Uuid::now_v7();
        let created_at = now();
        let expires_at = expires_at.trunc_subsecs(6);
        let created_text = encode_timestamp(created_at)?;
        let expires_text = encode_timestamp(expires_at)?;
        sqlx::query!(
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, last_seen_at, user_agent)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            id.hyphenated(),
            user_id.hyphenated(),
            &token_hash[..],
            created_text,
            expires_text,
            created_text,
            user_agent
        )
        .execute(&self.pool)
        .await
        .map_err(|error| {
            if is_violation(&error, ErrorKind::ForeignKeyViolation) {
                StoreError::NotFound
            } else {
                backend(error)
            }
        })?;
        Ok(Session {
            id,
            user_id,
            created_at,
            expires_at,
            last_seen_at: created_at,
            user_agent,
        })
    }

    async fn session_by_token_hash(
        &self,
        token_hash: [u8; 32],
        now: DateTime<Utc>,
    ) -> Result<Option<(Session, User)>, StoreError> {
        let now = now.trunc_subsecs(6);
        let now_text = encode_timestamp(now)?;
        let mut tx = self.begin_write().await?;
        let Some(row) = sqlx::query_as!(
            SessionRow,
            r#"SELECT s.id AS "id!: Hyphenated", s.user_id AS "user_id!: Hyphenated",
                      s.created_at AS "created_at!", s.expires_at AS "expires_at!",
                      s.last_seen_at AS "last_seen_at!", s.user_agent AS "user_agent?"
               FROM sessions s JOIN users u ON u.id = s.user_id
               WHERE s.token_hash = ? AND s.revoked_at IS NULL AND s.expires_at > ? AND u.active = 1"#,
            &token_hash[..],
            now_text
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(backend)?
        else {
            return Ok(None);
        };
        sqlx::query!(
            "UPDATE sessions SET last_seen_at = ? WHERE id = ?",
            now_text,
            row.id
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        let user = fetch_user(&mut *tx, row.user_id.into_uuid()).await?;
        tx.commit().await.map_err(backend)?;
        let mut session = row.into_session()?;
        session.last_seen_at = now;
        Ok(Some((session, user)))
    }

    async fn list_sessions(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<Session>, StoreError> {
        let now_text = encode_timestamp(now)?;
        sqlx::query_as!(
            SessionRow,
            r#"SELECT id AS "id!: Hyphenated", user_id AS "user_id!: Hyphenated",
                      created_at AS "created_at!", expires_at AS "expires_at!",
                      last_seen_at AS "last_seen_at!", user_agent AS "user_agent?"
               FROM sessions
               WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ?
               ORDER BY created_at, id"#,
            user_id.hyphenated(),
            now_text
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(SessionRow::into_session)
        .collect()
    }

    async fn revoke_session(&self, user_id: Uuid, session_id: Uuid) -> Result<(), StoreError> {
        let revoked_at = encode_timestamp(now())?;
        // Keeps the first revocation time, so revoking twice is harmless.
        let result = sqlx::query!(
            "UPDATE sessions SET revoked_at = COALESCE(revoked_at, ?) WHERE id = ? AND user_id = ?",
            revoked_at,
            session_id.hyphenated(),
            user_id.hyphenated()
        )
        .execute(&self.pool)
        .await
        .map_err(backend)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn list_all_sessions(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<(Session, User)>, StoreError> {
        let now_text = encode_timestamp(now)?;
        let rows = sqlx::query!(
            r#"SELECT s.id AS "session_id!: Hyphenated", s.user_id AS "user_id!: Hyphenated",
                      s.created_at AS "session_created_at!", s.expires_at AS "expires_at!",
                      s.last_seen_at AS "last_seen_at!", s.user_agent AS "user_agent?",
                      u.username AS "username!", u.display_name AS "display_name!",
                      u.role AS "role!", u.active AS "active!: bool",
                      u.created_at AS "user_created_at!"
               FROM sessions s JOIN users u ON u.id = s.user_id
               WHERE s.revoked_at IS NULL AND s.expires_at > ?
               ORDER BY s.last_seen_at DESC, s.id"#,
            now_text
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?;
        rows.into_iter()
            .map(|row| {
                let session = SessionRow {
                    id: row.session_id,
                    user_id: row.user_id,
                    created_at: row.session_created_at,
                    expires_at: row.expires_at,
                    last_seen_at: row.last_seen_at,
                    user_agent: row.user_agent,
                }
                .into_session()?;
                let user = UserRow {
                    id: row.user_id,
                    username: row.username,
                    display_name: row.display_name,
                    role: row.role,
                    active: row.active,
                    created_at: row.user_created_at,
                }
                .into_user()?;
                Ok((session, user))
            })
            .collect()
    }

    async fn revoke_any_session(&self, session_id: Uuid) -> Result<(), StoreError> {
        let revoked_at = encode_timestamp(now())?;
        // Keeps the first revocation time, so revoking twice is harmless.
        let result = sqlx::query!(
            "UPDATE sessions SET revoked_at = COALESCE(revoked_at, ?) WHERE id = ?",
            revoked_at,
            session_id.hyphenated()
        )
        .execute(&self.pool)
        .await
        .map_err(backend)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn update_settings(
        &self,
        business_name: Option<String>,
        serial_threshold: Option<Option<i64>>,
        fiscal_year_start_month: Option<u32>,
        isr: Option<IsrConfig>,
        report_language: Option<String>,
        vat_rates_bp: Option<Vec<u32>>,
    ) -> Result<BusinessSettings, StoreError> {
        if vat_rates_bp.as_ref().is_some_and(Vec::is_empty) {
            return Err(StoreError::Invalid(
                "the VAT rate list needs at least one rate".to_owned(),
            ));
        }
        let mut tx = self.begin_write().await?;
        let current = fetch_settings(&mut *tx).await?;
        let updated = BusinessSettings {
            business_name: business_name.unwrap_or(current.business_name),
            serial_threshold: serial_threshold.unwrap_or(current.serial_threshold),
            fiscal_year_start_month: fiscal_year_start_month
                .unwrap_or(current.fiscal_year_start_month),
            isr: isr.unwrap_or(current.isr),
            report_language: report_language.unwrap_or(current.report_language),
            vat_rates_bp: vat_rates_bp.unwrap_or(current.vat_rates_bp),
            ..current
        };
        let (tax_regime, isr_rate_bp, isr_basis) = isr_columns(&updated.isr);
        let isr_rate_bp = isr_rate_bp.map(i64::from);
        let fiscal_year_start_month = i64::from(updated.fiscal_year_start_month);
        let vat_rates_bp = vat_rates_column(&updated.vat_rates_bp);
        sqlx::query!(
            "UPDATE settings SET business_name = ?, serial_threshold = ?, fiscal_year_start_month = ?,
                                 tax_regime = ?, isr_rate_bp = ?, isr_basis = ?, report_language = ?,
                                 vat_rates_bp = ?
             WHERE id = 1",
            updated.business_name,
            updated.serial_threshold,
            fiscal_year_start_month,
            tax_regime,
            isr_rate_bp,
            isr_basis,
            updated.report_language,
            vat_rates_bp
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        tx.commit().await.map_err(backend)?;
        Ok(updated)
    }

    async fn business_profile(&self) -> Result<BusinessProfile, StoreError> {
        sqlx::query_as!(
            BusinessProfile,
            r#"SELECT legal_name AS "legal_name?", tax_id AS "tax_id?", address AS "address?",
                      phone AS "phone?", email AS "email?", website AS "website?",
                      brand_primary AS "brand_primary!", brand_secondary AS "brand_secondary!",
                      brand_accent AS "brand_accent!"
               FROM business_profile WHERE id = 1"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)
    }

    async fn update_business_profile(
        &self,
        profile: BusinessProfile,
    ) -> Result<BusinessProfile, StoreError> {
        let updated = sqlx::query!(
            "UPDATE business_profile
             SET legal_name = ?, tax_id = ?, address = ?, phone = ?, email = ?, website = ?,
                 brand_primary = ?, brand_secondary = ?, brand_accent = ?
             WHERE id = 1",
            profile.legal_name,
            profile.tax_id,
            profile.address,
            profile.phone,
            profile.email,
            profile.website,
            profile.brand_primary,
            profile.brand_secondary,
            profile.brand_accent
        )
        .execute(&self.pool)
        .await
        .map_err(backend)?;
        if updated.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(profile)
    }

    async fn logo(&self) -> Result<Option<Logo>, StoreError> {
        let Some(row) = sqlx::query!(
            r#"SELECT media_type AS "media_type!", bytes AS "bytes!: Vec<u8>",
                      sha256 AS "sha256!: Vec<u8>", updated_at AS "updated_at!"
               FROM business_logo WHERE id = 1"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        else {
            return Ok(None);
        };
        let sha256 = <[u8; 32]>::try_from(row.sha256.as_slice())
            .map_err(|error| corrupt("logo digest", &row.sha256.len().to_string(), error))?;
        Ok(Some(Logo {
            media_type: row.media_type,
            bytes: row.bytes,
            sha256,
            updated_at: decode_timestamp(&row.updated_at)?,
        }))
    }

    async fn set_logo(&self, logo: Option<Logo>) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        let initialized = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM business_profile WHERE id = 1) AS "initialized!: bool""#
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(backend)?;
        if !initialized {
            return Err(StoreError::NotFound);
        }
        match logo {
            Some(logo) => {
                let sha256 = logo.sha256.as_slice();
                let updated_at = encode_timestamp(logo.updated_at)?;
                sqlx::query!(
                    "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
                     VALUES (1, ?, ?, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET media_type = excluded.media_type,
                         bytes = excluded.bytes, sha256 = excluded.sha256,
                         updated_at = excluded.updated_at",
                    logo.media_type,
                    logo.bytes,
                    sha256,
                    updated_at
                )
                .execute(&mut *tx)
                .await
                .map_err(backend)?;
            }
            None => {
                sqlx::query!("DELETE FROM business_logo WHERE id = 1")
                    .execute(&mut *tx)
                    .await
                    .map_err(backend)?;
            }
        }
        tx.commit().await.map_err(backend)
    }

    async fn create_category(&self, category: NewCategory) -> Result<Category, StoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend)?;
        insert_category(&mut conn, &category).await
    }

    async fn update_category(
        &self,
        id: Uuid,
        name: Option<String>,
        active: Option<bool>,
    ) -> Result<Category, StoreError> {
        sqlx::query_as!(
            CategoryRow,
            r#"UPDATE categories SET name = COALESCE(?, name), active = COALESCE(?, active)
               WHERE id = ?
               RETURNING id AS "id!: Hyphenated", name AS "name!", level AS "level!",
                         active AS "active!: bool""#,
            name,
            active,
            id.hyphenated()
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(conflict_on_unique("name_taken"))?
        .ok_or(StoreError::NotFound)?
        .into_category()
    }

    async fn list_categories(&self) -> Result<Vec<Category>, StoreError> {
        sqlx::query_as!(
            CategoryRow,
            r#"SELECT id AS "id!: Hyphenated", name AS "name!", level AS "level!",
                      active AS "active!: bool"
               FROM categories ORDER BY created_at, id"#
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(CategoryRow::into_category)
        .collect()
    }

    async fn create_contact(&self, contact: NewContact) -> Result<Contact, StoreError> {
        let id = Uuid::now_v7();
        let created_at = encode_timestamp(now())?;
        sqlx::query!(
            "INSERT INTO contacts (id, name, kind, tax_id, active, created_at)
             VALUES (?, ?, ?, ?, 1, ?)",
            id.hyphenated(),
            contact.name,
            contact.kind.key(),
            contact.tax_id,
            created_at
        )
        .execute(&self.pool)
        .await
        .map_err(backend)?;
        Ok(Contact {
            id,
            name: contact.name,
            kind: contact.kind,
            tax_id: contact.tax_id,
            active: true,
        })
    }

    async fn update_contact(
        &self,
        id: Uuid,
        name: Option<String>,
        tax_id: Option<Option<String>>,
        active: Option<bool>,
    ) -> Result<Contact, StoreError> {
        let set_tax_id = tax_id.is_some();
        let tax_id = tax_id.flatten();
        sqlx::query_as!(
            ContactRow,
            r#"UPDATE contacts
               SET name = COALESCE(?, name), tax_id = CASE WHEN ? THEN ? ELSE tax_id END,
                   active = COALESCE(?, active)
               WHERE id = ?
               RETURNING id AS "id!: Hyphenated", name AS "name!", kind AS "kind!",
                         tax_id AS "tax_id?", active AS "active!: bool""#,
            name,
            set_tax_id,
            tax_id,
            active,
            id.hyphenated()
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_contact()
    }

    async fn list_contacts(&self) -> Result<Vec<Contact>, StoreError> {
        sqlx::query_as!(
            ContactRow,
            r#"SELECT id AS "id!: Hyphenated", name AS "name!", kind AS "kind!",
                      tax_id AS "tax_id?", active AS "active!: bool"
               FROM contacts ORDER BY created_at, id"#
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(ContactRow::into_contact)
        .collect()
    }

    async fn create_money_account(
        &self,
        account: NewMoneyAccount,
    ) -> Result<MoneyAccount, StoreError> {
        let id = Uuid::now_v7();
        let created_at = encode_timestamp(now())?;
        sqlx::query!(
            "INSERT INTO money_accounts (id, name, kind, currency, active, created_at)
             VALUES (?, ?, ?, ?, 1, ?)",
            id.hyphenated(),
            account.name,
            account.kind.key(),
            account.currency.code(),
            created_at
        )
        .execute(&self.pool)
        .await
        .map_err(conflict_on_unique("name_taken"))?;
        Ok(MoneyAccount {
            id,
            name: account.name,
            kind: account.kind,
            currency: account.currency,
            active: true,
        })
    }

    async fn update_money_account(
        &self,
        id: Uuid,
        name: Option<String>,
        active: Option<bool>,
    ) -> Result<MoneyAccount, StoreError> {
        sqlx::query_as!(
            MoneyAccountRow,
            r#"UPDATE money_accounts SET name = COALESCE(?, name), active = COALESCE(?, active)
               WHERE id = ?
               RETURNING id AS "id!: Hyphenated", name AS "name!", kind AS "kind!",
                         currency AS "currency!", active AS "active!: bool""#,
            name,
            active,
            id.hyphenated()
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(conflict_on_unique("name_taken"))?
        .ok_or(StoreError::NotFound)?
        .into_money_account()
    }

    async fn list_money_accounts(&self) -> Result<Vec<MoneyAccount>, StoreError> {
        sqlx::query_as!(
            MoneyAccountRow,
            r#"SELECT id AS "id!: Hyphenated", name AS "name!", kind AS "kind!",
                      currency AS "currency!", active AS "active!: bool"
               FROM money_accounts ORDER BY created_at, id"#
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(MoneyAccountRow::into_money_account)
        .collect()
    }

    async fn create_product(&self, product: NewProduct) -> Result<Product, StoreError> {
        let id = Uuid::now_v7();
        let created_at = encode_timestamp(now())?;
        let revenue_category_id = product.revenue_category_id.map(|id| id.hyphenated());
        let sku_key = product.sku.as_deref().map(product_key);
        let name_key = product_key(&product.name);
        sqlx::query!(
            "INSERT INTO products
                 (id, sku, sku_key, name, name_key, kind, serial_tracked, unit, revenue_category_id,
                  active, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
            id.hyphenated(),
            product.sku,
            sku_key,
            product.name,
            name_key,
            product.kind.key(),
            product.serial_tracked,
            product.unit,
            revenue_category_id,
            created_at
        )
        .execute(&self.pool)
        .await
        .map_err(product_write_error)?;
        Ok(Product {
            id,
            sku: product.sku,
            name: product.name,
            kind: product.kind,
            serial_tracked: product.serial_tracked,
            unit: product.unit,
            revenue_category_id: product.revenue_category_id,
            active: true,
        })
    }

    async fn update_product(
        &self,
        id: Uuid,
        name: Option<String>,
        sku: Option<Option<String>>,
        revenue_category_id: Option<Option<Uuid>>,
        active: Option<bool>,
    ) -> Result<Product, StoreError> {
        let name_key = name.as_deref().map(product_key);
        let set_sku = sku.is_some();
        let sku = sku.flatten();
        let sku_key = sku.as_deref().map(product_key);
        let set_revenue_category = revenue_category_id.is_some();
        let revenue_category_id = revenue_category_id.flatten().map(|id| id.hyphenated());
        sqlx::query_as!(
            ProductRow,
            r#"UPDATE products
               SET name = COALESCE(?, name), name_key = COALESCE(?, name_key),
                   sku = CASE WHEN ? THEN ? ELSE sku END,
                   sku_key = CASE WHEN ? THEN ? ELSE sku_key END,
                   revenue_category_id = CASE WHEN ? THEN ? ELSE revenue_category_id END,
                   active = COALESCE(?, active)
               WHERE id = ?
               RETURNING id AS "id!: Hyphenated", sku AS "sku?", name AS "name!", kind AS "kind!",
                         serial_tracked AS "serial_tracked!: bool", unit AS "unit!",
                         revenue_category_id AS "revenue_category_id?: Hyphenated",
                         active AS "active!: bool""#,
            name,
            name_key,
            set_sku,
            sku,
            set_sku,
            sku_key,
            set_revenue_category,
            revenue_category_id,
            active,
            id.hyphenated()
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(product_write_error)?
        .ok_or(StoreError::NotFound)?
        .into_product()
    }

    async fn list_products(&self) -> Result<Vec<Product>, StoreError> {
        sqlx::query_as!(
            ProductRow,
            r#"SELECT id AS "id!: Hyphenated", sku AS "sku?", name AS "name!", kind AS "kind!",
                      serial_tracked AS "serial_tracked!: bool", unit AS "unit!",
                      revenue_category_id AS "revenue_category_id?: Hyphenated",
                      active AS "active!: bool"
               FROM products ORDER BY created_at, id"#
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(ProductRow::into_product)
        .collect()
    }

    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError> {
        let mut tx = self.begin().await?;
        tx.post_journal_entry(entry).await?;
        tx.commit().await
    }

    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend)?;
        fetch_journal_entry(&mut conn, id).await
    }

    async fn operation_detail(&self, id: Uuid) -> Result<OperationDetail, StoreError> {
        // One read transaction, so the status, settlements and movements are from one moment.
        // The entry never changes, so it is read afterwards: with a single connection (the
        // in-memory store) the transaction must be finished first.
        let mut tx = self.pool.begin().await.map_err(backend)?;
        let operation = operations::fetch_operation(&mut *tx, id).await?;
        let lines = operations::fetch_lines(&mut *tx, id).await?;
        let settlements = operations::fetch_settlements_for_operation(&mut *tx, id).await?;
        let movements = operations::fetch_money_movements(&mut *tx, id).await?;
        tx.commit().await.map_err(backend)?;
        let entry = self.journal_entry(operation.journal_entry_id).await?;
        Ok(OperationDetail {
            operation,
            lines,
            settlements,
            movements,
            entry,
        })
    }

    async fn opening_stock_left(&self, id: Uuid) -> Result<Vec<StockLeft>, StoreError> {
        inventory::opening_stock_left(&self.pool, id).await
    }

    async fn list_operations(
        &self,
        filter: OperationFilter,
    ) -> Result<Vec<ListedOperation>, StoreError> {
        operations::list_operations(&self.pool, &filter).await
    }

    async fn list_open_items(
        &self,
        kind: OpenItemKind,
        only_open: bool,
    ) -> Result<Vec<(OpenItem, NaiveDate)>, StoreError> {
        operations::list_open_items(&self.pool, kind, only_open).await
    }

    async fn money_account_balances(&self) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
        operations::money_account_balances(&self.pool, None).await
    }

    async fn account_balance(
        &self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError> {
        report::account_balance(&self.pool, account, up_to).await
    }

    async fn stock(&self) -> Result<Vec<StockRow>, StoreError> {
        inventory::stock(&self.pool).await
    }

    async fn serial_items_for_product(
        &self,
        product_id: Uuid,
        status: Option<SerialStatus>,
    ) -> Result<Vec<SerialItem>, StoreError> {
        if !inventory::product_exists(&self.pool, product_id).await? {
            return Err(StoreError::NotFound);
        }
        inventory::serial_items_for_product(&self.pool, product_id, status).await
    }

    async fn list_fixed_assets(&self) -> Result<Vec<FixedAsset>, StoreError> {
        assets::list_fixed_assets(&self.pool).await
    }

    async fn put_recipe(&self, recipe: NewRecipe) -> Result<Recipe, StoreError> {
        let mut tx = self.begin_write().await?;
        let saved = recipes::put_recipe(&mut tx, recipe).await?;
        tx.commit().await.map_err(backend)?;
        Ok(saved)
    }

    async fn recipe(&self, product_id: Uuid) -> Result<Recipe, StoreError> {
        recipes::fetch_recipe(&self.pool, product_id)
            .await?
            .ok_or(StoreError::NotFound)
    }

    async fn list_recipes(&self) -> Result<Vec<Recipe>, StoreError> {
        recipes::list_recipes(&self.pool).await
    }

    async fn delete_recipe(&self, product_id: Uuid) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        recipes::delete_recipe(&mut tx, product_id).await?;
        tx.commit().await.map_err(backend)
    }

    /// Closes the pool and waits for its connections, so the file is released.
    async fn close(&self) {
        self.pool.close().await;
    }

    fn supports_backup(&self) -> bool {
        true
    }

    async fn backup_to(&self, target: &Path) -> Result<(), StoreError> {
        backup::vacuum_into(&self.pool, target).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn cache_size(store: &SqliteStore) -> i64 {
        sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_local_file_keeps_a_small_pool_and_page_cache() {
        let dir = std::env::temp_dir().join(format!("gridflow-local-pool-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = SqliteStore::open_file(&dir.join("local.db")).await.unwrap();
        assert_eq!(local.pool.options().get_max_connections(), 2);
        assert_eq!(cache_size(&local).await, -512);
        local.close().await;

        let url = format!(
            "sqlite://{}",
            dir.join("server.db").to_string_lossy().replace('\\', "/")
        );
        let server = SqliteStore::connect(&url).await.unwrap();
        assert_eq!(server.pool.options().get_max_connections(), 10);
        assert_eq!(cache_size(&server).await, -2000);
        server.close().await;
        std::fs::remove_dir_all(&dir).ok();
    }
}
