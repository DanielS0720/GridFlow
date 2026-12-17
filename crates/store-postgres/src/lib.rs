#![doc = "PostgreSQL implementation of the GridFlow storage contract."]

use std::fmt::Display;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, SubsecRound, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{
    BusinessSettings, NewUser, Role, Session, Store, StoreError, User, normalize_username,
};
use sqlx::error::ErrorKind;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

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
        sqlx::migrate!()
            .run(&pool)
            .await
            .map_err(|error| StoreError::Backend(error.to_string()))?;
        Ok(PgStore { pool })
    }

    /// Starts a transaction that always runs at READ COMMITTED, whatever the server default is.
    ///
    /// The row and table locks taken by [`Store::initialize`] and [`Store::update_user`] rely on
    /// READ COMMITTED: a statement that waits for a lock re-reads the newest committed row
    /// instead of failing with a serialization error.
    async fn begin(&self) -> Result<Transaction<'static, Postgres>, StoreError> {
        self.pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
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

#[async_trait]
impl Store for PgStore {
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
    ) -> Result<User, StoreError> {
        let mut tx = self.begin().await?;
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
        sqlx::query!(
            "INSERT INTO settings (id, business_name, base_currency) VALUES (1, $1, $2)",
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
        let row = sqlx::query!("SELECT business_name, base_currency FROM settings WHERE id = 1")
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
        let mut tx = self.begin().await?;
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

    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError> {
        entry
            .validate()
            .map_err(|error| StoreError::Invalid(error.to_string()))?;
        let mut tx = self.begin().await?;
        sqlx::query!(
            "INSERT INTO journal_entries (id, entry_date, memo, reverses_id, created_at)
             VALUES ($1, $2, $3, $4, $5)",
            entry.id,
            entry.date,
            entry.memo,
            entry.reverses,
            now()
        )
        .execute(&mut *tx)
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
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
        }
        tx.commit().await.map_err(backend)
    }

    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError> {
        let header = sqlx::query!(
            "SELECT entry_date, memo, reverses_id FROM journal_entries WHERE id = $1",
            id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?;
        let lines = sqlx::query!(
            "SELECT account_kind, account_key, debit, credit, category_id
             FROM journal_lines WHERE entry_id = $1 ORDER BY line_no",
            id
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

    async fn account_balance(
        &self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError> {
        let (account_kind, account_key) = encode_account(account);
        // `SUM` of a BIGINT is a NUMERIC, so the totals are exact beyond 2^53. The difference is
        // cast back to BIGINT, which fails loudly instead of wrapping if it does not fit.
        sqlx::query_scalar!(
            r#"SELECT COALESCE(SUM(l.debit) - SUM(l.credit), 0)::BIGINT AS "balance!"
               FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
               WHERE l.account_kind = $1 AND l.account_key = $2 AND e.entry_date <= $3"#,
            account_kind,
            account_key,
            up_to
        )
        .fetch_one(&self.pool)
        .await
        .map_err(backend)
    }
}
