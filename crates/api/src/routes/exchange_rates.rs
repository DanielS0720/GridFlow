//! `/api/v1/exchange-rates`: exchange rates suggested by an outside source.
//!
//! A suggestion is only a suggestion (spec §7.2): operations take the `rate` the client sends,
//! which may differ from it.

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::AppState;
use crate::auth::extract::AuthUser;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::routes::operations::rate_text;

/// The only base currency a source can suggest rates for: the rates are pesos per foreign unit.
const SUPPORTED_BASE_CURRENCY: &str = "MXN";
/// The only foreign currency a source can suggest a rate for.
const SUPPORTED_CURRENCY: &str = "USD";
/// What the response says the rate came from.
const SOURCE: &str = "banxico_fix";

/// What to suggest a rate for.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct SuggestedRateQuery {
    /// The foreign currency. Only `USD` has a suggested rate.
    #[param(example = "USD")]
    pub currency: String,
    /// The day of the operation, `YYYY-MM-DD`.
    pub date: NaiveDate,
}

/// A suggested exchange rate.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SuggestedRateResponse {
    #[schema(example = "USD")]
    pub currency: String,
    /// The day the rate was published for: the requested day, or the last business day before it
    /// when the source published nothing for it.
    pub date: NaiveDate,
    /// Base-currency units per unit of `currency`, a decimal string with exactly 6 decimals, in
    /// the format operations take.
    #[schema(example = "17.123400")]
    pub rate: String,
    /// Where the rate comes from, such as `banxico_fix`.
    #[schema(example = "banxico_fix")]
    pub source: String,
}

/// Suggests the exchange rate of a foreign currency to the base currency on a day: Banxico's FIX
/// of that day, or the last one published before it when it is not a business day. Any signed-in
/// user can ask. Only `USD` with the base currency `MXN` is supported.
///
/// The rate is only a suggestion: operations take the `rate` the client sends.
#[utoipa::path(
    get,
    path = "/exchange-rates/suggested",
    tag = "exchange-rates",
    security(("bearer" = [])),
    params(SuggestedRateQuery),
    responses(
        (status = 200, description = "The suggested rate", body = SuggestedRateResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "The source published no rate in the days before the date (`not_found`)", body = ErrorBody),
        (status = 409, description = "No exchange-rate source is configured (`fx_source_disabled`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The currency is not `USD`, the base currency is not `MXN`, or a parameter is missing, invalid or unknown (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
        (status = 502, description = "The source could not be reached or answered with something unreadable (`fx_source_error`)", body = ErrorBody),
    )
)]
pub async fn suggested_exchange_rate(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(query): ApiQuery<SuggestedRateQuery>,
) -> Result<Json<SuggestedRateResponse>, ApiError> {
    let settings = state.store.settings().await?;
    if settings.base_currency.code() != SUPPORTED_BASE_CURRENCY {
        return Err(ApiError::Validation(format!(
            "exchange-rate suggestions need the base currency {SUPPORTED_BASE_CURRENCY}"
        )));
    }
    if !query.currency.eq_ignore_ascii_case(SUPPORTED_CURRENCY) {
        return Err(ApiError::Validation(format!(
            "only {SUPPORTED_CURRENCY} has a suggested exchange rate"
        )));
    }
    let source = state.fx.as_ref().ok_or(ApiError::FxSourceDisabled)?;
    let (date, rate) = source
        .usd_fix(query.date)
        .await
        .map_err(|error| {
            tracing::warn!(%error, requested = %query.date, "exchange-rate source failed");
            ApiError::FxSourceError
        })?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(SuggestedRateResponse {
        currency: SUPPORTED_CURRENCY.to_owned(),
        date,
        rate: rate_text(rate),
        source: SOURCE.to_owned(),
    }))
}
