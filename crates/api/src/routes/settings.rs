//! `/api/v1/settings`: the business-wide settings.

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use gridflow_core::Currency;
use gridflow_store::BusinessSettings;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::{AuthUser, OwnerOnly};
use crate::dto::nullable;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::validate;

/// The business settings as the API shows them.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingsDto {
    #[schema(example = "Acme Supplies")]
    pub business_name: String,
    /// The ISO 4217 code of the currency the books are kept in. It cannot be changed.
    #[schema(value_type = String, example = "MXN")]
    pub base_currency: Currency,
    /// The last day of the last closed period. Operations dated on or before it are refused.
    /// `null` while no period has been closed.
    pub closed_through: Option<NaiveDate>,
    /// A unit cost, in minor units of the base currency, above which GridFlow suggests tracking
    /// a product by serial number. `null` means the suggestion is off.
    #[schema(example = 5_000_000)]
    pub serial_threshold: Option<i64>,
}

impl From<BusinessSettings> for SettingsDto {
    fn from(settings: BusinessSettings) -> Self {
        SettingsDto {
            business_name: settings.business_name,
            base_currency: settings.base_currency,
            closed_through: settings.closed_through,
            serial_threshold: settings.serial_threshold,
        }
    }
}

/// What to change about the settings. Fields left out stay as they are.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettingsRequest {
    /// The new business name, 1 to 200 characters after trimming.
    pub business_name: Option<String>,
    /// The new serial-number threshold, at least 1. `null` turns the suggestion off; leaving the
    /// field out keeps the current value.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<i64>)]
    pub serial_threshold: Option<Option<i64>>,
}

/// The business settings.
#[utoipa::path(
    get,
    path = "/settings",
    tag = "settings",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The settings", body = SettingsDto),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn get_settings(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<SettingsDto>, ApiError> {
    Ok(Json(state.store.settings().await?.into()))
}

/// Changes the business name and/or the serial-number threshold. Owners only.
#[utoipa::path(
    patch,
    path = "/settings",
    tag = "settings",
    security(("bearer" = [])),
    request_body = UpdateSettingsRequest,
    responses(
        (status = 200, description = "The settings after the change", body = SettingsDto),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid or unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_settings(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiJson(request): ApiJson<UpdateSettingsRequest>,
) -> Result<Json<SettingsDto>, ApiError> {
    let business_name = request
        .business_name
        .as_deref()
        .map(validate::business_name)
        .transpose()?;
    if let Some(Some(threshold)) = request.serial_threshold
        && threshold < 1
    {
        return Err(ApiError::Validation(
            "serial_threshold must be at least 1, or null to turn it off".into(),
        ));
    }
    let settings = state
        .store
        .update_settings(business_name, request.serial_threshold)
        .await?;
    Ok(Json(settings.into()))
}
