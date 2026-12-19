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

/// What the `Debug` output of a request or response shows instead of a password or a token.
pub(crate) const REDACTED: &str = "<redacted>";

/// Reads a currency from its ISO 4217 code. Use it with
/// `#[serde(deserialize_with = "crate::dto::currency")]`.
///
/// [`Currency`] holds its code as a `&'static str`, so the `Deserialize` that serde derives for
/// it requires `'de: 'static`: it can only read from `'static` input, and any type that holds a
/// `Currency` and derives `Deserialize` fails to compile ("lifetime may not live long enough").
/// This helper reads an owned `String` and looks it up with [`Currency::parse`] instead. The
/// proper fix belongs in `gridflow-core`: a hand-written `Deserialize` for `Currency` that goes
/// through `String`. Once it is there, this helper and its `deserialize_with` uses can go.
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
