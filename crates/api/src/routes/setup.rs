//! `POST /api/v1/setup`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_core::Currency;
use gridflow_store::{BusinessSettings, NewUser, Role};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::password::{hash_password_blocking, validate_password};
use crate::dto::UserDto;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::validate;

const MAX_BUSINESS_NAME_CHARS: usize = 200;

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
        let business_name = validate::trimmed(
            "business_name",
            &self.business_name,
            MAX_BUSINESS_NAME_CHARS,
        )?;
        let base_currency = Currency::parse(self.base_currency.trim()).map_err(|_| {
            ApiError::Validation("base_currency is not a supported ISO 4217 currency code".into())
        })?;
        let username = validate::username(&self.username)?;
        let display_name = validate::display_name(&self.display_name)?;
        validate_password(&self.password)?;
        Ok(ValidSetup {
            settings: BusinessSettings::new(business_name, base_currency),
            username,
            display_name,
            password: self.password,
        })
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
    let password_hash = hash_password_blocking(password).await?;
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
        assert_eq!(valid.settings.serial_threshold, Some(5_000_000));
        assert_eq!(valid.settings.closed_through, None);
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
}
