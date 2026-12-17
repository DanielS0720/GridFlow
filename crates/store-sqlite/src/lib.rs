#![doc = "SQLite implementation of the GridFlow storage contract."]

pub mod backup;

use std::fmt::Display;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, SubsecRound, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{
    BusinessSettings, NewUser, Role, Session, Store, StoreError, User, normalize_username,
};
use sqlx::error::ErrorKind;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Executor, Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

static MIGRATOR: Migrator = sqlx::migrate!();

/// Timestamps are stored as fixed-width UTC text, so text order is chronological order and SQL
/// can compare them directly.
const TIMESTAMP_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";
const DATE_FORMAT: &str = "%Y-%m-%d";
/// The fixed width only holds for four-digit years.
const MAX_YEAR: i32 = 9999;

/// The SQLite implementation of [`Store`].
#[derive(Debug, Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
}

impl SqliteStore {
    /// Opens (creating it if missing) the database file at `url`, enables foreign keys and WAL,
    /// and applies the embedded migrations. An existing file with pending migrations is copied to
    /// a `.backup-v<version>-<timestamp>.db` file next to it first (see [`backup`]).
    pub async fn connect(url: &str) -> Result<SqliteStore, StoreError> {
        let options = SqliteConnectOptions::from_str(url)
            .map_err(backend)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));
        let filename = options.get_filename().to_owned();
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .map_err(backend)?;
        backup::backup_before_migrating(&pool, &filename).await?;
        SqliteStore::migrated(pool).await
    }

    /// A private in-memory database on a single connection, for tests.
    pub async fn in_memory() -> Result<SqliteStore, StoreError> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(backend)?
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
        MIGRATOR
            .run(&pool)
            .await
            .map_err(|error| StoreError::Backend(error.to_string()))?;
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

#[async_trait]
impl Store for SqliteStore {
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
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
        sqlx::query!(
            "INSERT INTO settings (id, business_name, base_currency) VALUES (1, ?, ?)",
            settings.business_name,
            settings.base_currency.code()
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
        let user = insert_user(&mut tx, &owner).await?;
        tx.commit().await.map_err(backend)?;
        Ok(user)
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
        let row = sqlx::query!(
            r#"SELECT business_name AS "business_name!", base_currency AS "base_currency!"
               FROM settings WHERE id = 1"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?;
        let base_currency = Currency::parse(&row.base_currency)
            .map_err(|error| corrupt("currency", &row.base_currency, error))?;
        Ok(BusinessSettings {
            business_name: row.business_name,
            base_currency,
        })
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

    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError> {
        entry
            .validate()
            .map_err(|error| StoreError::Invalid(error.to_string()))?;
        let entry_date = encode_date(entry.date)?;
        let created_at = encode_timestamp(now())?;
        let mut tx = self.begin_write().await?;
        sqlx::query!(
            "INSERT INTO journal_entries (id, entry_date, memo, reverses_id, created_at)
             VALUES (?, ?, ?, ?, ?)",
            entry.id.hyphenated(),
            entry_date,
            entry.memo,
            entry.reverses.map(|id| id.hyphenated()),
            created_at
        )
        .execute(&mut *tx)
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
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
        }
        tx.commit().await.map_err(backend)
    }

    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError> {
        let header = sqlx::query!(
            r#"SELECT entry_date AS "entry_date!", memo AS "memo!",
                      reverses_id AS "reverses_id?: Hyphenated"
               FROM journal_entries WHERE id = ?"#,
            id.hyphenated()
        )
        .fetch_optional(&self.pool)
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
        .fetch_all(&self.pool)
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

    async fn account_balance(
        &self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError> {
        let (account_kind, account_key) = encode_account(account);
        let up_to = encode_date(up_to)?;
        // Each line has one zero side, so `debit - credit` stays inside i64 and the sum is exact.
        sqlx::query_scalar!(
            r#"SELECT COALESCE(SUM(l.debit - l.credit), 0) AS "balance!: i64"
               FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
               WHERE l.account_kind = ? AND l.account_key = ? AND e.entry_date <= ?"#,
            account_kind,
            account_key,
            up_to
        )
        .fetch_one(&self.pool)
        .await
        .map_err(backend)
    }
}
