//! `POST /api/v1/setup`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use gridflow_core::Currency;
use gridflow_store::{BusinessSettings, NewUser, Role, User, normalize_username};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::password::{hash_password, validate_password};
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;

const MAX_BUSINESS_NAME_CHARS: usize = 200;
const MAX_DISPLAY_NAME_CHARS: usize = 100;
const MIN_USERNAME_CHARS: usize = 3;
const MAX_USERNAME_CHARS: usize = 32;

/// A user as the API shows it. It never carries a password hash.
#[derive(Debug, Serialize, ToSchema)]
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

/// What the first-run setup needs: the business and its owner.
#[derive(Deserialize, ToSchema)]
pub struct SetupRequest {
    /// The business name, 1 to 200 characters after trimming.
    #[schema(example = "Acme Supplies")]
    pub business_name: String,
    /// The ISO 4217 code of the currency the books are kept in, such as `MXN`.
    #[schema(example = "MXN")]
    pub base_currency: String,
    /// The owner's login name: 3 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`, compared
    /// without regard to case or surrounding spaces.
    #[schema(example = "daniel")]
    pub username: String,
    /// The owner's display name, 1 to 100 characters after trimming.
    #[schema(example = "Daniel Suarez")]
    pub display_name: String,
    /// The owner's password, 10 to 128 characters.
    #[schema(
        format = Password,
        write_only,
        min_length = 10,
        max_length = 128,
        example = "correct horse battery"
    )]
    pub password: String,
}

/// The created owner.
#[derive(Debug, Serialize, ToSchema)]
pub struct SetupResponse {
    pub user: UserDto,
}

struct ValidSetup {
    settings: BusinessSettings,
    username: String,
    display_name: String,
    password: String,
}

impl SetupRequest {
    fn validate(self) -> Result<ValidSetup, ApiError> {
        let business_name = trimmed(
            "business_name",
            &self.business_name,
            MAX_BUSINESS_NAME_CHARS,
        )?;
        let base_currency = Currency::parse(self.base_currency.trim()).map_err(|_| {
            ApiError::Validation(format!(
                "base_currency is not a supported currency: {}",
                self.base_currency
            ))
        })?;
        let username = normalize_username(&self.username);
        validate_username(&username)?;
        let display_name = trimmed("display_name", &self.display_name, MAX_DISPLAY_NAME_CHARS)?;
        validate_password(&self.password)?;
        Ok(ValidSetup {
            settings: BusinessSettings {
                business_name,
                base_currency,
            },
            username,
            display_name,
            password: self.password,
        })
    }
}

fn trimmed(field: &str, value: &str, max_chars: usize) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    if (1..=max_chars).contains(&length) {
        Ok(value.to_owned())
    } else {
        Err(ApiError::Validation(format!(
            "{field} must be between 1 and {max_chars} characters"
        )))
    }
}

fn validate_username(username: &str) -> Result<(), ApiError> {
    let length = username.chars().count();
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    if (MIN_USERNAME_CHARS..=MAX_USERNAME_CHARS).contains(&length) && username.chars().all(allowed)
    {
        Ok(())
    } else {
        Err(ApiError::Validation(format!(
            "username must be {MIN_USERNAME_CHARS} to {MAX_USERNAME_CHARS} characters of a-z, 0-9, '.', '_' or '-'"
        )))
    }
}

/// Creates the business settings and its first user, the owner. Works exactly once.
#[utoipa::path(
    post,
    path = "/setup",
    tag = "setup",
    request_body = SetupRequest,
    responses(
        (status = 201, description = "The business was set up and the owner created", body = SetupResponse),
        (status = 409, description = "The business is already set up (`already_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn setup(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<SetupRequest>,
) -> Result<(StatusCode, Json<SetupResponse>), ApiError> {
    let ValidSetup {
        settings,
        username,
        display_name,
        password,
    } = request.validate()?;
    if state.store.is_initialized().await? {
        return Err(ApiError::AlreadyInitialized);
    }
    let password_hash = tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|error| ApiError::Backend(format!("the hashing task failed: {error}")))??;
    let owner = NewUser {
        username,
        display_name,
        password_hash,
        role: Role::Owner,
    };
    let user = state.store.initialize(settings, owner).await?;
    Ok((
        StatusCode::CREATED,
        Json(SetupResponse { user: user.into() }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> SetupRequest {
        SetupRequest {
            business_name: " Acme ".into(),
            base_currency: " mxn ".into(),
            username: " Daniel ".into(),
            display_name: " Daniel Suarez ".into(),
            password: "correct horse battery".into(),
        }
    }

    #[test]
    fn a_valid_request_is_normalized() {
        let valid = request().validate().unwrap();
        assert_eq!(valid.settings.business_name, "Acme");
        assert_eq!(valid.settings.base_currency.code(), "MXN");
        assert_eq!(valid.username, "daniel");
        assert_eq!(valid.display_name, "Daniel Suarez");
        assert_eq!(valid.password, "correct horse battery");
    }

    #[test]
    fn every_invalid_field_is_a_validation_error() {
        let mutations: [fn(&mut SetupRequest); 7] = [
            |r| r.business_name = "  ".into(),
            |r| r.business_name = "x".repeat(201),
            |r| r.base_currency = "XXX".into(),
            |r| r.username = "ab".into(),
            |r| r.display_name = String::new(),
            |r| r.display_name = "x".repeat(101),
            |r| r.password = "short".into(),
        ];
        for mutate in mutations {
            let mut invalid = request();
            mutate(&mut invalid);
            assert!(matches!(invalid.validate(), Err(ApiError::Validation(_))));
        }
    }

    #[test]
    fn usernames_allow_only_lowercase_ascii_digits_and_separators() {
        for good in ["abc", "a.b_c-9", &"a".repeat(32)] {
            assert!(validate_username(good).is_ok(), "{good}");
        }
        for bad in ["", "ab", &"a".repeat(33), "A", "a b", "a@b", "ñandú", "a/b"] {
            assert!(validate_username(bad).is_err(), "{bad}");
        }
    }
}
