#![doc = "GridFlow storage contract: the `Store` trait, its row types and a shared test suite."]

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[cfg(feature = "contract")]
pub mod contract;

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

/// The business-wide settings written once by [`Store::initialize`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusinessSettings {
    pub business_name: String,
    pub base_currency: Currency,
}

/// The canonical form of a username: surrounding whitespace removed, lower-cased.
///
/// Every [`Store`] method that takes a username applies it, so `Daniel` and ` daniel ` are the
/// same user.
pub fn normalize_username(username: &str) -> String {
    username.trim().to_lowercase()
}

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
}

/// Persistent storage for GridFlow, implemented once per database engine.
///
/// Each implementation must pass `contract::run_all` (cargo feature `contract`). The contract
/// only compares timestamps at whole-second precision, because engines store them differently.
#[async_trait]
pub trait Store: Send + Sync {
    /// Writes the settings and the first user in one transaction.
    ///
    /// Fails with [`StoreError::AlreadyInitialized`] if any user exists. Of two concurrent calls
    /// on an empty store exactly one succeeds and the other fails with that error. The caller
    /// passes [`Role::Owner`] in `owner.role`.
    async fn initialize(
        &self,
        settings: BusinessSettings,
        owner: NewUser,
    ) -> Result<User, StoreError>;

    /// Whether [`Store::initialize`] has succeeded.
    async fn is_initialized(&self) -> Result<bool, StoreError>;

    /// The highest applied migration number.
    async fn schema_version(&self) -> Result<i64, StoreError>;

    /// The business settings, or [`StoreError::NotFound`] before [`Store::initialize`].
    async fn settings(&self) -> Result<BusinessSettings, StoreError>;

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

    /// Writes the entry header and all its lines in one transaction, keeping the line order.
    ///
    /// The entry is checked with [`JournalEntry::validate`] first, because its fields are public
    /// and it can be built without `JournalEntry::new`; a broken entry fails with
    /// [`StoreError::Invalid`] before anything is written. An id that already exists is an error
    /// and leaves the store unchanged.
    async fn post_journal_entry(&self, entry: &JournalEntry) -> Result<(), StoreError>;

    /// [`StoreError::NotFound`] if there is no such entry.
    async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError>;

    /// Total debit minus total credit of `account` over entries dated `<= up_to`.
    async fn account_balance(
        &self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError>;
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
        let settings = BusinessSettings {
            business_name: "Acme".into(),
            base_currency: Currency::parse("MXN").unwrap(),
        };
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["base_currency"], "MXN");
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
}
