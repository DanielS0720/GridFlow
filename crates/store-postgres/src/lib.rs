#![doc = "PostgreSQL implementation of the GridFlow storage contract."]

mod assets;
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

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, SubsecRound, Utc};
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
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::report::PgReader;
use crate::tx::PgTx;

/// The PostgreSQL implementation of [`Store`].
///
/// Timestamps are `TIMESTAMPTZ`, which keeps microseconds, so every timestamp is truncated to
/// microseconds before it is written and what is returned equals what is stored.
#[derive(Debug, Clone)]
pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    /// Connects to the PostgreSQL database at `url` and applies the embedded migrations.
    pub async fn connect(url: &str) -> Result<PgStore, StoreError> {
        let pool = PgPoolOptions::new().connect(url).await.map_err(backend)?;
        apply_migrations(&pool).await.map_err(backend)?;
        keys::backfill_product_keys(&pool).await?;
        Ok(PgStore { pool })
    }

    /// Starts a transaction that always runs at READ COMMITTED, whatever the server default is.
    ///
    /// The row and table locks taken by [`Store::initialize`], [`Store::update_user`] and the
    /// [`StoreTx`] lock methods rely on READ COMMITTED: a statement that waits for a lock
    /// re-reads the newest committed row instead of failing with a serialization error.
    async fn begin_read_committed(&self) -> Result<Transaction<'static, Postgres>, StoreError> {
        self.pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await
            .map_err(backend)
    }
}

/// Applies the embedded migrations that the database does not have yet.
async fn apply_migrations(pool: &PgPool) -> Result<(), sqlx::Error> {
    Ok(sqlx::migrate!().run(pool).await?)
}

/// The SQLSTATE of a statement that waited longer than `lock_timeout`.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// How the [`StoreError::Backend`] text of a statement that waited too long for a lock starts,
/// whatever the language of the server's own message, which follows it.
pub const LOCK_TIMED_OUT: &str = "a lock was not given in time: ";

fn backend(error: sqlx::Error) -> StoreError {
    let code = error.as_database_error().and_then(|error| error.code());
    StoreError::Backend(if code.as_deref() == Some(LOCK_NOT_AVAILABLE) {
        format!("{LOCK_TIMED_OUT}{error}")
    } else {
        error.to_string()
    })
}

fn corrupt(what: &str, value: &str, reason: impl Display) -> StoreError {
    StoreError::Backend(format!("stored {what} {value:?} is invalid: {reason}"))
}

fn is_violation(error: &sqlx::Error, kind: ErrorKind) -> bool {
    matches!(error, sqlx::Error::Database(db_error) if db_error.kind() == kind)
}

/// The current time at the precision the database keeps.
fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(6)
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
    id: Uuid,
    username: String,
    display_name: String,
    role: String,
    active: bool,
    created_at: DateTime<Utc>,
}

impl UserRow {
    fn into_user(self) -> Result<User, StoreError> {
        Ok(User {
            id: self.id,
            username: self.username,
            display_name: self.display_name,
            role: Role::parse(&self.role)
                .ok_or_else(|| corrupt("role", &self.role, "unknown role"))?,
            active: self.active,
            created_at: self.created_at,
        })
    }
}

struct SettingsRow {
    business_name: String,
    base_currency: String,
    closed_through: Option<NaiveDate>,
    serial_threshold: Option<i64>,
    fiscal_year_start_month: i32,
    tax_regime: String,
    isr_rate_bp: Option<i32>,
    isr_basis: Option<String>,
    report_language: String,
    vat_rates_bp: String,
}

impl SettingsRow {
    fn into_settings(self) -> Result<BusinessSettings, StoreError> {
        let base_currency = Currency::parse(&self.base_currency)
            .map_err(|error| corrupt("currency", &self.base_currency, error))?;
        let fiscal_year_start_month =
            u32::try_from(self.fiscal_year_start_month).map_err(|error| {
                corrupt(
                    "fiscal year start month",
                    &self.fiscal_year_start_month.to_string(),
                    error,
                )
            })?;
        let isr = isr_from_columns(
            &self.tax_regime,
            self.isr_rate_bp.map(i64::from),
            self.isr_basis.as_deref(),
        )
        .map_err(|reason| corrupt("tax regime", &self.tax_regime, reason))?;
        let vat_rates_bp = vat_rates_from_column(&self.vat_rates_bp)
            .map_err(|reason| corrupt("VAT rates", &self.vat_rates_bp, reason))?;
        Ok(BusinessSettings {
            business_name: self.business_name,
            base_currency,
            closed_through: self.closed_through,
            serial_threshold: self.serial_threshold,
            fiscal_year_start_month,
            isr,
            report_language: self.report_language,
            vat_rates_bp,
        })
    }
}

/// A `u32` setting as the `INTEGER` column holds it. A value that does not fit becomes
/// `i32::MAX`, which the column's CHECK refuses like any other out-of-range value.
fn setting_int(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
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
            sqlx::Error::Database(db_error) if db_error.constraint() == Some("products_name_ci_unique")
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

pub(crate) struct CategoryRow {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) level: String,
    pub(crate) active: bool,
}

impl CategoryRow {
    pub(crate) fn into_category(self) -> Result<Category, StoreError> {
        Ok(Category {
            id: self.id,
            name: self.name,
            level: CategoryLevel::from_key(&self.level)
                .ok_or_else(|| corrupt("category level", &self.level, "unknown level"))?,
            active: self.active,
        })
    }
}

pub(crate) struct ContactRow {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) tax_id: Option<String>,
    pub(crate) active: bool,
}

impl ContactRow {
    pub(crate) fn into_contact(self) -> Result<Contact, StoreError> {
        Ok(Contact {
            id: self.id,
            name: self.name,
            kind: ContactKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("contact kind", &self.kind, "unknown kind"))?,
            tax_id: self.tax_id,
            active: self.active,
        })
    }
}

pub(crate) struct MoneyAccountRow {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) currency: String,
    pub(crate) active: bool,
}

impl MoneyAccountRow {
    pub(crate) fn into_money_account(self) -> Result<MoneyAccount, StoreError> {
        Ok(MoneyAccount {
            id: self.id,
            name: self.name,
            kind: MoneyAccountKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("money account kind", &self.kind, "unknown kind"))?,
            currency: Currency::parse(&self.currency)
                .map_err(|error| corrupt("currency", &self.currency, error))?,
            active: self.active,
        })
    }
}

pub(crate) struct ProductRow {
    pub(crate) id: Uuid,
    pub(crate) sku: Option<String>,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) serial_tracked: bool,
    pub(crate) unit: String,
    pub(crate) revenue_category_id: Option<Uuid>,
    pub(crate) active: bool,
}

impl ProductRow {
    pub(crate) fn into_product(self) -> Result<Product, StoreError> {
        Ok(Product {
            id: self.id,
            sku: self.sku,
            name: self.name,
            kind: ProductKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("product kind", &self.kind, "unknown kind"))?,
            serial_tracked: self.serial_tracked,
            unit: self.unit,
            revenue_category_id: self.revenue_category_id,
            active: self.active,
        })
    }
}

struct SessionRow {
    id: Uuid,
    user_id: Uuid,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
    user_agent: Option<String>,
}

impl SessionRow {
    fn into_session(self) -> Session {
        Session {
            id: self.id,
            user_id: self.user_id,
            created_at: self.created_at,
            expires_at: self.expires_at,
            last_seen_at: self.last_seen_at,
            user_agent: self.user_agent,
        }
    }
}

/// Inserts an active user with a normalized username. The only user-chosen unique value is the
/// username, so a unique violation means it is taken.
pub(crate) async fn fetch_journal_entry(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<JournalEntry, StoreError> {
    let header = sqlx::query!(
        "SELECT entry_date, memo, reverses_id FROM journal_entries WHERE id = $1",
        id
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?;
    let lines = sqlx::query!(
        "SELECT account_kind, account_key, debit, credit, category_id
         FROM journal_lines WHERE entry_id = $1 ORDER BY line_no",
        id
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
            category_id: row.category_id,
        })
    })
    .collect::<Result<Vec<_>, StoreError>>()?;
    Ok(JournalEntry {
        id,
        date: header.entry_date,
        memo: header.memo,
        reverses: header.reverses_id,
        lines,
    })
}

async fn insert_user(conn: &mut PgConnection, user: &NewUser) -> Result<User, StoreError> {
    let id = Uuid::now_v7();
    let username = normalize_username(&user.username);
    let created_at = now();
    sqlx::query!(
        "INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
         VALUES ($1, $2, $3, $4, $5, TRUE, $6)",
        id,
        username,
        user.display_name,
        user.password_hash,
        user.role.as_str(),
        created_at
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

/// Inserts an active category. The only user-chosen unique value is the name within its level.
async fn insert_category(
    conn: &mut PgConnection,
    category: &NewCategory,
) -> Result<Category, StoreError> {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO categories (id, name, level, active, created_at) VALUES ($1, $2, $3, TRUE, $4)",
        id,
        category.name,
        category.level.key(),
        now()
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
impl Store for PgStore {
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
        categories: Vec<NewCategory>,
    ) -> Result<User, StoreError> {
        let mut tx = self.begin_read_committed().await?;
        // Blocks every other `initialize` (and any concurrent user write) until this transaction
        // ends. The existence check below then runs on a fresh snapshot that already contains
        // whatever the previous holder committed. Plain reads are not blocked.
        sqlx::query!("LOCK TABLE users IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
        let has_users =
            sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "has_users!""#)
                .fetch_one(&mut *tx)
                .await
                .map_err(backend)?;
        if has_users {
            return Err(StoreError::AlreadyInitialized);
        }
        let (tax_regime, isr_rate_bp, isr_basis) = isr_columns(&settings.isr);
        sqlx::query!(
            "INSERT INTO settings (id, business_name, base_currency, closed_through, serial_threshold,
                                   fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis,
                                   report_language, vat_rates_bp)
             VALUES (1, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            settings.business_name,
            settings.base_currency.code(),
            settings.closed_through,
            settings.serial_threshold,
            setting_int(settings.fiscal_year_start_month),
            tax_regime,
            isr_rate_bp.map(setting_int),
            isr_basis,
            settings.report_language,
            vat_rates_column(&settings.vat_rates_bp)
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
        Ok(Box::new(PgTx {
            tx: self.begin_read_committed().await?,
        }))
    }

    async fn read_snapshot(&self) -> Result<Box<dyn ReportReader>, StoreError> {
        // Every statement of the reader sees the snapshot its first statement took.
        let tx = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(backend)?;
        Ok(Box::new(PgReader { tx }))
    }

    async fn is_initialized(&self) -> Result<bool, StoreError> {
        sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "has_users!""#)
            .fetch_one(&self.pool)
            .await
            .map_err(backend)
    }

    async fn schema_version(&self) -> Result<i64, StoreError> {
        sqlx::query_scalar!(
            r#"SELECT COALESCE(MAX(version), 0) AS "version!" FROM _sqlx_migrations WHERE success"#
        )
        .fetch_one(&self.pool)
        .await
        .map_err(backend)
    }

    async fn settings(&self) -> Result<BusinessSettings, StoreError> {
        sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold,
                    fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis, report_language,
                    vat_rates_bp
             FROM settings WHERE id = 1"
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()
    }

    async fn create_user(&self, user: NewUser) -> Result<User, StoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend)?;
        insert_user(&mut conn, &user).await
    }

    async fn user_by_id(&self, id: Uuid) -> Result<User, StoreError> {
        sqlx::query_as!(
            UserRow,
            r#"SELECT id, username, display_name, role, active, created_at
               FROM users WHERE id = $1"#,
            id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_user()
    }

    async fn credentials_by_username(
        &self,
        username: &str,
    ) -> Result<Option<(User, String)>, StoreError> {
        let username = normalize_username(username);
        let Some(row) = sqlx::query!(
            r#"SELECT id, username, display_name, role, active, created_at, password_hash
               FROM users WHERE username = $1"#,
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
            r#"SELECT id, username, display_name, role, active, created_at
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
        let mut tx = self.begin_read_committed().await?;
        // One statement locks the target and every active owner, in id order. A fixed order means
        // two concurrent updates queue up instead of deadlocking. A locked row that another
        // transaction changed while this one waited is re-checked against the filter and dropped
        // if it no longer matches, so the owner count below only holds rows that stay active
        // owners until this transaction ends. That is what makes two concurrent demotions of the
        // last two owners resolve to one success and one `LastOwner`. `NO KEY UPDATE` conflicts
        // with itself but not with the foreign-key checks of concurrent session inserts.
        let rows = sqlx::query_as!(
            UserRow,
            r#"SELECT id, username, display_name, role, active, created_at
               FROM users
               WHERE (role = 'owner' AND active) OR id = $1
               ORDER BY id
               FOR NO KEY UPDATE"#,
            id
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(backend)?;
        let mut current = None;
        let mut other_active_owners = 0_usize;
        for row in rows {
            if row.id == id {
                current = Some(row.into_user()?);
            } else {
                other_active_owners += 1;
            }
        }
        let current = current.ok_or(StoreError::NotFound)?;
        let new_role = role.unwrap_or(current.role);
        let new_active = active.unwrap_or(current.active);
        if new_role == current.role && new_active == current.active {
            return Ok(current);
        }

        let was_active_owner = current.role == Role::Owner && current.active;
        let stays_active_owner = new_role == Role::Owner && new_active;
        if was_active_owner && !stays_active_owner && other_active_owners == 0 {
            return Err(StoreError::LastOwner);
        }

        sqlx::query!(
            "UPDATE users SET role = $1, active = $2 WHERE id = $3",
            new_role.as_str(),
            new_active,
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        let revoked_at = now();
        sqlx::query!(
            "UPDATE sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL",
            revoked_at,
            id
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
        let mut tx = self.begin_read_committed().await?;
        // The row lock of this statement is held until the commit, so a concurrent `update_user`
        // of the same user waits and then sees the new state. Activating can only add an active
        // owner, never remove one, so the last-owner rule needs no check here.
        let user = sqlx::query_as!(
            UserRow,
            r#"UPDATE users SET password_hash = $1, active = (active OR $2) WHERE id = $3
               RETURNING id, username, display_name, role, active, created_at"#,
            password_hash,
            activate,
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_user()?;
        sqlx::query!(
            "UPDATE sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL",
            now(),
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        tx.commit().await.map_err(backend)?;
        Ok(user)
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
        sqlx::query!(
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, last_seen_at, user_agent)
             VALUES ($1, $2, $3, $4, $5, $4, $6)",
            id,
            user_id,
            &token_hash[..],
            created_at,
            expires_at,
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
        // One statement checks the session and its user and stamps `last_seen_at`, so a hit is
        // atomic.
        let Some(row) = sqlx::query!(
            r#"UPDATE sessions s SET last_seen_at = $2
               FROM users u
               WHERE u.id = s.user_id AND s.token_hash = $1 AND s.revoked_at IS NULL
                 AND s.expires_at > $2 AND u.active
               RETURNING s.id AS "session_id!", s.user_id AS "user_id!",
                         s.created_at AS "session_created_at!", s.expires_at AS "expires_at!",
                         s.last_seen_at AS "last_seen_at!", s.user_agent AS "user_agent?",
                         u.username AS "username!", u.display_name AS "display_name!",
                         u.role AS "role!", u.active AS "active!",
                         u.created_at AS "user_created_at!""#,
            &token_hash[..],
            now
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        else {
            return Ok(None);
        };
        let session = SessionRow {
            id: row.session_id,
            user_id: row.user_id,
            created_at: row.session_created_at,
            expires_at: row.expires_at,
            last_seen_at: row.last_seen_at,
            user_agent: row.user_agent,
        }
        .into_session();
        let user = UserRow {
            id: row.user_id,
            username: row.username,
            display_name: row.display_name,
            role: row.role,
            active: row.active,
            created_at: row.user_created_at,
        }
        .into_user()?;
        Ok(Some((session, user)))
    }

    async fn list_sessions(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<Session>, StoreError> {
        let rows = sqlx::query_as!(
            SessionRow,
            r#"SELECT id, user_id, created_at, expires_at, last_seen_at, user_agent
               FROM sessions
               WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > $2
               ORDER BY created_at, id"#,
            user_id,
            now.trunc_subsecs(6)
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?;
        Ok(rows.into_iter().map(SessionRow::into_session).collect())
    }

    async fn revoke_session(&self, user_id: Uuid, session_id: Uuid) -> Result<(), StoreError> {
        // Keeps the first revocation time, so revoking twice is harmless.
        let result = sqlx::query!(
            "UPDATE sessions SET revoked_at = COALESCE(revoked_at, $1) WHERE id = $2 AND user_id = $3",
            now(),
            session_id,
            user_id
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
        let rows = sqlx::query!(
            r#"SELECT s.id AS "session_id!", s.user_id AS "user_id!",
                      s.created_at AS "session_created_at!", s.expires_at AS "expires_at!",
                      s.last_seen_at AS "last_seen_at!", s.user_agent AS "user_agent?",
                      u.username AS "username!", u.display_name AS "display_name!",
                      u.role AS "role!", u.active AS "active!",
                      u.created_at AS "user_created_at!"
               FROM sessions s JOIN users u ON u.id = s.user_id
               WHERE s.revoked_at IS NULL AND s.expires_at > $1
               ORDER BY s.last_seen_at DESC, s.id"#,
            now.trunc_subsecs(6)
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
                .into_session();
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
        // Keeps the first revocation time, so revoking twice is harmless.
        let result = sqlx::query!(
            "UPDATE sessions SET revoked_at = COALESCE(revoked_at, $1) WHERE id = $2",
            now(),
            session_id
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
        let mut tx = self.begin_read_committed().await?;
        // The settings row first, as the lock order of `StoreTx` requires: a period close or a
        // posting in flight finishes before this change, and later ones see it.
        let current = sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold,
                    fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis, report_language,
                    vat_rates_bp
             FROM settings WHERE id = 1 FOR UPDATE"
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()?;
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
        sqlx::query!(
            "UPDATE settings SET business_name = $1, serial_threshold = $2,
                                 fiscal_year_start_month = $3, tax_regime = $4, isr_rate_bp = $5,
                                 isr_basis = $6, report_language = $7, vat_rates_bp = $8
             WHERE id = 1",
            updated.business_name,
            updated.serial_threshold,
            setting_int(updated.fiscal_year_start_month),
            tax_regime,
            isr_rate_bp.map(setting_int),
            isr_basis,
            updated.report_language,
            vat_rates_column(&updated.vat_rates_bp)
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
            "SELECT legal_name, tax_id, address, phone, email, website,
                    brand_primary, brand_secondary, brand_accent
             FROM business_profile WHERE id = 1"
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
             SET legal_name = $1, tax_id = $2, address = $3, phone = $4, email = $5, website = $6,
                 brand_primary = $7, brand_secondary = $8, brand_accent = $9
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
            "SELECT media_type, bytes, sha256, updated_at FROM business_logo WHERE id = 1"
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
            updated_at: row.updated_at,
        }))
    }

    async fn set_logo(&self, logo: Option<Logo>) -> Result<(), StoreError> {
        let mut tx = self.begin_read_committed().await?;
        let initialized = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM business_profile WHERE id = 1) AS "initialized!""#
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(backend)?;
        if !initialized {
            return Err(StoreError::NotFound);
        }
        match logo {
            Some(logo) => {
                sqlx::query!(
                    "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
                     VALUES (1, $1, $2, $3, $4)
                     ON CONFLICT (id) DO UPDATE SET media_type = excluded.media_type,
                         bytes = excluded.bytes, sha256 = excluded.sha256,
                         updated_at = excluded.updated_at",
                    logo.media_type,
                    logo.bytes,
                    logo.sha256.as_slice(),
                    logo.updated_at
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
            "UPDATE categories SET name = COALESCE($2, name), active = COALESCE($3, active)
             WHERE id = $1
             RETURNING id, name, level, active",
            id,
            name,
            active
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
            "SELECT id, name, level, active FROM categories ORDER BY created_at, id"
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
        sqlx::query!(
            "INSERT INTO contacts (id, name, kind, tax_id, active, created_at)
             VALUES ($1, $2, $3, $4, TRUE, $5)",
            id,
            contact.name,
            contact.kind.key(),
            contact.tax_id,
            now()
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
            "UPDATE contacts
             SET name = COALESCE($2, name), tax_id = CASE WHEN $3 THEN $4 ELSE tax_id END,
                 active = COALESCE($5, active)
             WHERE id = $1
             RETURNING id, name, kind, tax_id, active",
            id,
            name,
            set_tax_id,
            tax_id,
            active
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
            "SELECT id, name, kind, tax_id, active FROM contacts ORDER BY created_at, id"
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
        sqlx::query!(
            "INSERT INTO money_accounts (id, name, kind, currency, active, created_at)
             VALUES ($1, $2, $3, $4, TRUE, $5)",
            id,
            account.name,
            account.kind.key(),
            account.currency.code(),
            now()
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
            "UPDATE money_accounts SET name = COALESCE($2, name), active = COALESCE($3, active)
             WHERE id = $1
             RETURNING id, name, kind, currency, active",
            id,
            name,
            active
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
            "SELECT id, name, kind, currency, active FROM money_accounts ORDER BY created_at, id"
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
        let sku_key = product.sku.as_deref().map(product_key);
        let name_key = product_key(&product.name);
        sqlx::query!(
            "INSERT INTO products
                 (id, sku, sku_key, name, name_key, kind, serial_tracked, unit, revenue_category_id,
                  active, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, TRUE, $10)",
            id,
            product.sku,
            sku_key,
            product.name,
            name_key,
            product.kind.key(),
            product.serial_tracked,
            product.unit,
            product.revenue_category_id,
            now()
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
        let revenue_category_id = revenue_category_id.flatten();
        sqlx::query_as!(
            ProductRow,
            "UPDATE products
             SET name = COALESCE($2, name), name_key = COALESCE($3, name_key),
                 sku = CASE WHEN $4 THEN $5 ELSE sku END,
                 sku_key = CASE WHEN $4 THEN $6 ELSE sku_key END,
                 revenue_category_id = CASE WHEN $7 THEN $8 ELSE revenue_category_id END,
                 active = COALESCE($9, active)
             WHERE id = $1
             RETURNING id, sku, name, kind, serial_tracked, unit, revenue_category_id, active",
            id,
            name,
            name_key,
            set_sku,
            sku,
            sku_key,
            set_revenue_category,
            revenue_category_id,
            active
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
            "SELECT id, sku, name, kind, serial_tracked, unit, revenue_category_id, active
             FROM products ORDER BY created_at, id"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(backend)?
        .into_iter()
        .map(ProductRow::into_product)
        .collect()
    }

    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError> {
        let mut tx = Store::begin(self).await?;
        tx.post_journal_entry(entry).await?;
        tx.commit().await
    }

    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend)?;
        fetch_journal_entry(&mut conn, id).await
    }

    async fn operation_detail(&self, id: Uuid) -> Result<OperationDetail, StoreError> {
        // One read-only snapshot, so the status, settlements and movements are from one moment.
        let mut tx = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(backend)?;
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
        let mut tx = self.begin_read_committed().await?;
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
        let mut tx = self.begin_read_committed().await?;
        recipes::delete_recipe(&mut tx, product_id).await?;
        tx.commit().await.map_err(backend)
    }

    /// PostgreSQL is backed up with its own tools (`pg_dump`), never by the API.
    async fn backup_to(&self, _target: &Path) -> Result<(), StoreError> {
        Err(StoreError::Unsupported("backup"))
    }

    async fn close(&self) {
        self.pool.close().await;
    }
}
