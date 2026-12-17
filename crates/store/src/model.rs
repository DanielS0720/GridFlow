//! The rows a [`Store`](crate::Store) reads and writes.

use chrono::{DateTime, NaiveDate, Utc};
use gridflow_core::{CategoryLevel, Currency};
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
    }
}
