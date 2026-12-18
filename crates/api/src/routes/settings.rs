//! `/api/v1/settings`: the business-wide settings.

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use gridflow_core::{Currency, IsrBasis, IsrConfig, TaxRegime};
use gridflow_store::BusinessSettings;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::{AuthUser, OwnerOnly};
use crate::dto::nullable;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::validate;

/// The languages a report can be written in.
const REPORT_LANGUAGES: [&str; 2] = ["es", "en"];

/// The tax regime behind the estimated income tax (ISR). It is the same shape when read and when
/// written, so the value of `GET /settings` can be sent back to `PATCH /settings`.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxRegimeDto {
    /// `none` (not registered with the SAT: no estimate, the default), `resico_pf`,
    /// `actividad_empresarial`, `persona_moral_general` or `custom`.
    #[schema(value_type = String, example = "persona_moral_general")]
    pub regime: TaxRegime,
    /// The rate in basis points (3000 = 30 %), 1 to 10000. Required for `actividad_empresarial`
    /// and `custom`; `persona_moral_general` uses 3000 when it is left out; `none` and
    /// `resico_pf` take none, because RESICO's rate comes from its monthly table.
    #[schema(example = 3000)]
    pub rate_bp: Option<u32>,
    /// The amount the rate applies to: `income` or `operating_profit`. Required for `custom`;
    /// `actividad_empresarial` and `persona_moral_general` always use `operating_profit`;
    /// `none` and `resico_pf` take none.
    #[schema(value_type = Option<String>, example = "operating_profit")]
    pub basis: Option<IsrBasis>,
}

impl From<IsrConfig> for TaxRegimeDto {
    fn from(isr: IsrConfig) -> Self {
        TaxRegimeDto {
            regime: isr.regime,
            rate_bp: isr.rate_bp,
            basis: isr.basis,
        }
    }
}

impl From<TaxRegimeDto> for IsrConfig {
    fn from(dto: TaxRegimeDto) -> Self {
        IsrConfig {
            regime: dto.regime,
            rate_bp: dto.rate_bp,
            basis: dto.basis,
        }
    }
}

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
    /// The month the fiscal year starts: 1 (January, the default) to 12 (December).
    #[schema(example = 1)]
    pub fiscal_year_start_month: u32,
    /// The tax regime behind the estimated income tax. `none` is the default.
    pub tax_regime: TaxRegimeDto,
    /// The language reports use unless a request asks for another: `es` (the default) or `en`.
    #[schema(example = "es")]
    pub report_language: String,
}

impl From<BusinessSettings> for SettingsDto {
    fn from(settings: BusinessSettings) -> Self {
        SettingsDto {
            business_name: settings.business_name,
            base_currency: settings.base_currency,
            closed_through: settings.closed_through,
            serial_threshold: settings.serial_threshold,
            fiscal_year_start_month: settings.fiscal_year_start_month,
            tax_regime: settings.isr.into(),
            report_language: settings.report_language,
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
    /// The month the fiscal year starts, 1 (January) to 12 (December).
    #[schema(example = 4)]
    pub fiscal_year_start_month: Option<u32>,
    /// The new tax regime. It replaces the whole setting, so a rate or basis left out is not kept
    /// from the previous regime. Checked against the business's base currency: `resico_pf`
    /// needs MXN.
    pub tax_regime: Option<TaxRegimeDto>,
    /// The new default language of reports: `es` or `en`.
    #[schema(example = "en")]
    pub report_language: Option<String>,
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

/// Changes the business name, the serial-number threshold, the fiscal year start month, the tax
/// regime and/or the report language. Owners only.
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
    if let Some(month) = request.fiscal_year_start_month
        && !(1..=12).contains(&month)
    {
        return Err(ApiError::Validation(
            "fiscal_year_start_month must be between 1 and 12".into(),
        ));
    }
    if let Some(language) = request.report_language.as_deref()
        && !REPORT_LANGUAGES.contains(&language)
    {
        return Err(ApiError::Validation(
            "report_language must be es or en".into(),
        ));
    }
    let isr = match request.tax_regime {
        Some(tax_regime) => {
            let base_currency = state.store.settings().await?.base_currency;
            Some(IsrConfig::from(tax_regime).validate(base_currency)?)
        }
        None => None,
    };
    let settings = state
        .store
        .update_settings(
            business_name,
            request.serial_threshold,
            request.fiscal_year_start_month,
            isr,
            request.report_language,
        )
        .await?;
    Ok(Json(settings.into()))
}
