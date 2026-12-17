//! The rows a [`Store`](crate::Store) reads and writes.

use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::Currency;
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
