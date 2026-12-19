//! Request and response pieces shared by several routes.

use chrono::{DateTime, Utc};
use gridflow_core::Currency;
use gridflow_store::{Role, User};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Reads a field that may be absent, `null` or a value as `None`, `Some(None)` and
/// `Some(Some(value))`, so a PATCH body can tell "leave it" from "clear it". Use it with
/// `#[serde(default, deserialize_with = "crate::dto::nullable")]`.
pub(crate) fn nullable<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Reads a currency from its ISO 4217 code. [`Currency`]'s own `Deserialize` only accepts
/// `'static` input, so response types read their currencies through this. Use it with
/// `#[serde(deserialize_with = "crate::dto::currency")]`.
pub(crate) fn currency<'de, D>(deserializer: D) -> Result<Currency, D::Error>
where
    D: Deserializer<'de>,
{
    let code = String::deserialize(deserializer)?;
    Currency::parse(&code).map_err(serde::de::Error::custom)
}

/// A user as the API shows it. It never carries a password hash.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UserDto {
    pub id: Uuid,
    /// Lower-case login name.
    #[schema(example = "daniel")]
    pub username: String,
    #[schema(example = "Daniel Suarez")]
    pub display_name: String,
    /// One of `owner`, `bookkeeper` or `viewer`.
    #[schema(value_type = String, example = "owner")]
    pub role: Role,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

impl From<User> for UserDto {
    fn from(user: User) -> Self {
        UserDto {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            role: user.role,
            active: user.active,
            created_at: user.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Deserialize)]
    struct Patch {
        #[serde(default, deserialize_with = "nullable")]
        value: Option<Option<i64>>,
    }

    #[test]
    fn nullable_tells_absent_from_null_from_a_value() {
        let parse = |json: &str| serde_json::from_str::<Patch>(json).unwrap().value;
        assert_eq!(parse("{}"), None);
        assert_eq!(parse(r#"{"value":null}"#), Some(None));
        assert_eq!(parse(r#"{"value":7}"#), Some(Some(7)));
        assert!(serde_json::from_str::<Patch>(r#"{"value":"7"}"#).is_err());
    }
}
