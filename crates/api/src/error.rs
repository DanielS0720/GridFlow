//! The API error type and its JSON representation.

use std::time::Duration;

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::NaiveDate;
use gridflow_core::{CoreError, Quantity};
use gridflow_store::{IdempotencyRecord, StoreError};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

/// The JSON body of every error response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ErrorBody {
    /// A stable machine-readable error code such as `not_found`.
    pub code: String,
    /// A human-readable description in English.
    pub message: String,
    /// Where in the request the error is; absent when the error is not about one line.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub details: Option<ErrorDetails>,
}

/// Which part of the request an error is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ErrorDetails {
    /// The 0-based index of the line in the request's list of lines (an opening's `inventory`).
    pub line: usize,
}

/// Every way a request can fail, with a fixed HTTP status and error code.
#[derive(Debug, Error)]
pub enum ApiError {
    #[error("invalid username or password")]
    InvalidCredentials,
    #[error("authentication is required")]
    Unauthenticated,
    #[error("you do not have permission to perform this action")]
    Forbidden,
    /// `403 setup_code_required`: the setup code is missing or wrong; the answer does not say
    /// which (see [`crate::SetupGate`]).
    #[error("this server needs its setup code: look for it in the server's log")]
    SetupCodeRequired,
    #[error("resource not found")]
    NotFound,
    #[error("the method is not allowed for this resource")]
    MethodNotAllowed,
    #[error("the business is already initialized")]
    AlreadyInitialized,
    #[error("the change would leave no active owner")]
    LastOwner,
    /// `409` with a stable code. Besides the uniqueness codes of master data (`username_taken`,
    /// `name_taken`, `sku_taken`), operations use: `period_closed` (dated in a closed period),
    /// `insufficient_stock` (see also [`ApiError::InsufficientStockAtDate`] and
    /// [`ApiError::SerialUnavailableAtDate`]), `serial_taken` (a unit in stock or sold already
    /// has the serial number; also when cancelling a supplier return or a write-off would give
    /// two live units the same serial),
    /// `serial_unavailable` (unknown, sold or otherwise not in stock), `layer_consumed` (stock
    /// it brought in was already used), `has_dependents` (other active operations depend on
    /// it), `already_cancelled`, `not_cancellable`, `asset_not_active` (a disposed fixed asset
    /// or one whose purchase was cancelled), `no_opening` (there is no active opening whose cost
    /// to correct), `idempotency_key_reused` (the key already recorded another request).
    /// `opening_exists` has its own variant, [`ApiError::OpeningExists`].
    #[error("the request conflicts with existing data ({0})")]
    Conflict(&'static str),
    /// `409 opening_exists`: an opening balance cannot be recorded now, either because one is
    /// active or because other operations were recorded first. The message says which.
    #[error("{0}")]
    OpeningExists(&'static str),
    /// `409 insufficient_stock`: a sale asked for more than the product has. It names the
    /// product, which is the owner's own data, and the quantity that is available.
    #[error("insufficient stock for {product}: {available} available")]
    InsufficientStock {
        product: String,
        available: Quantity,
    },
    /// `409 insufficient_stock_at_date`: a stock-out asked for more than the layers dated on or
    /// before its own date still hold, although the product's open stock as a whole would cover
    /// it (owner decision D1-A: stock that arrives later, that a later cancellation brings back,
    /// or that later operations already took, cannot be used; nor can goods whose cost was changed
    /// later). Also a cancellation that would take a layer out of stock before the day its goods
    /// came back, and a cost correction, or the cancellation of one, dated before the last day
    /// its goods were used or corrected. It names the product, the date and what was available
    /// on it.
    /// `cost_changed_on` is the last day a purchase discount or a cost correction, or the
    /// cancellation of one, changed the cost of goods that are there but cannot be used on `date`.
    #[error(
        "insufficient stock for {product} on {date}: {available} available{}",
        cost_reason(.cost_changed_on)
    )]
    InsufficientStockAtDate {
        product: String,
        date: NaiveDate,
        available: Quantity,
        cost_changed_on: Option<NaiveDate>,
    },
    /// `409 insufficient_stock_at_date` for one serial unit that was in stock on `date`, but whose
    /// cost a purchase discount or a cost correction, or the cancellation of one, changed on
    /// `changed_on`, after it. It says no quantity, as other units may be free.
    #[error(
        "serial {serial} of {product} cannot be used on {date}, nor on any day before \
         {changed_on}, as a purchase discount or a cost correction changed its cost"
    )]
    SerialCostChangedLater {
        product: String,
        serial: String,
        date: NaiveDate,
        changed_on: NaiveDate,
    },
    /// `409 serial_unavailable_at_date`: a serial unit is in stock now but came in, or was
    /// brought back by a cancellation, only after the date of the operation that takes it out. It
    /// names the serial number, the owner's own data.
    #[error("serial {serial} was not in stock on {date}")]
    SerialUnavailableAtDate { serial: String, date: NaiveDate },
    #[error("{0}")]
    Validation(String),
    /// `422 before_source_date`: a return, discount or settlement is dated before the document
    /// it is about. The message says which kind of document.
    #[error("{0}")]
    BeforeSourceDate(&'static str),
    /// `error`, which is about one line of the request: its status, code and message, plus
    /// `details.line`. Built with [`ApiError::at_line`].
    #[error("{error}")]
    AtLine { line: usize, error: Box<ApiError> },
    /// `413 payload_too_large`: a raw upload, such as the business logo, is over its size limit.
    /// JSON bodies that are too large stay `422 validation_error` (see [`crate::extract::ApiJson`]).
    #[error("the request body is too large")]
    PayloadTooLarge,
    #[error("the business has not been initialized yet")]
    NotInitialized,
    /// `409 fx_source_disabled`: no exchange-rate source is configured.
    #[error("no exchange-rate source is configured")]
    FxSourceDisabled,
    /// `502 fx_source_error`: the exchange-rate source failed or answered with something
    /// unreadable. The cause is logged, never returned: it must not reveal the source's
    /// credentials or answer.
    #[error("the exchange-rate source failed")]
    FxSourceError,
    /// `503 server_busy`: every render permit, or the one of the backups, stayed taken for the
    /// whole wait (see [`crate::RenderLimiter`] and [`crate::BackupLimiter`]). Sent with
    /// `Retry-After: 5`.
    #[error("the server is busy with other reports or a backup; try again shortly")]
    Busy,
    /// `429 too_many_attempts`: too many sign-ins or setup codes failed from this address, or
    /// too many sign-ins for this username (see [`crate::LoginLimiter`]). Sent with
    /// `Retry-After`. The same answer whether or not the username exists.
    #[error("too many failed attempts; try again later")]
    TooManyAttempts { retry_after: Duration },
    /// `409 backup_not_supported`: the server keeps its data in PostgreSQL, whose backups are
    /// made with `pg_dump`, not through the API.
    #[error("this server keeps its data in PostgreSQL; back it up with pg_dump (see the README)")]
    BackupNotSupported,
    /// Internal: the request's idempotency key already recorded this same request. A route turns
    /// it into that operation with [`crate::ops::replay`]; one that forgets to answers `500`.
    #[error("internal error")]
    AlreadyRecorded(Box<IdempotencyRecord>),
    /// The detail is logged, never returned to the client.
    #[error("internal error")]
    Backend(String),
}

/// The reason of a refusal when the cost of the goods changed later: what is before and after the
/// day of the change. It promises no date for the operation, which may need goods that came later.
const COST_REASON: (&str, &str) = (
    "; some of its goods cannot be used before ",
    ", as a purchase discount or a cost correction changed their cost",
);

fn cost_reason(changed_on: &Option<NaiveDate>) -> String {
    changed_on.map_or_else(String::new, |day| {
        format!("{}{day}{}", COST_REASON.0, COST_REASON.1)
    })
}

/// What a refusal by date is about ([`ApiError::InsufficientStockAtDate`] and
/// [`ApiError::SerialUnavailableAtDate`]), read back from its message, so that a client can say
/// it in the user's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingAtDate {
    Stock {
        product: String,
        date: NaiveDate,
        available: Quantity,
    },
    Serial {
        serial: String,
        date: NaiveDate,
    },
}

impl MissingAtDate {
    /// Reads the `message` of an error with `code`: the inverse of the texts of [`ApiError`].
    /// `None` for any other code or text, such as [`ApiError::SerialCostChangedLater`], which has
    /// no quantity.
    pub fn parse(code: &str, message: &str) -> Option<MissingAtDate> {
        match code {
            "insufficient_stock_at_date" => {
                // The product's name may hold any text, so the rest is read from the end.
                let message = match message.strip_suffix(COST_REASON.1) {
                    Some(reasoned) => reasoned.rsplit_once(COST_REASON.0)?.0,
                    None => message,
                };
                let rest = message.strip_prefix("insufficient stock for ")?;
                let (rest, available) = rest.strip_suffix(" available")?.rsplit_once(": ")?;
                let (product, date) = rest.rsplit_once(" on ")?;
                Some(MissingAtDate::Stock {
                    product: product.to_owned(),
                    date: date.parse().ok()?,
                    available: Quantity::parse(available).ok()?,
                })
            }
            "serial_unavailable_at_date" => {
                let rest = message.strip_prefix("serial ")?;
                let (serial, date) = rest.rsplit_once(" was not in stock on ")?;
                Some(MissingAtDate::Serial {
                    serial: serial.to_owned(),
                    date: date.parse().ok()?,
                })
            }
            _ => None,
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => ApiError::NotFound,
            StoreError::Conflict(code) => ApiError::Conflict(code),
            StoreError::AlreadyInitialized => ApiError::AlreadyInitialized,
            StoreError::LastOwner => ApiError::LastOwner,
            StoreError::Invalid(message) => ApiError::Validation(message),
            StoreError::Backend(detail) => ApiError::Backend(detail),
            // A handler that offers an engine-specific feature maps its own `Unsupported` code
            // (the backup download does); anywhere else it is a server bug.
            StoreError::Unsupported(feature) => {
                ApiError::Backend(format!("unsupported store feature: {feature}"))
            }
        }
    }
}

/// Every core error is a rule the request broke, so it is a validation error, except
/// `InsufficientStock`, which depends on the stock on hand and is a conflict. The messages are
/// fixed text: nothing a client sent is echoed back, not even in `UnknownCurrency`.
impl From<CoreError> for ApiError {
    fn from(error: CoreError) -> Self {
        let message = match error {
            CoreError::UnknownCurrency(_) => "unknown currency code".to_owned(),
            CoreError::CurrencyMismatch { .. } => "currencies do not match".to_owned(),
            CoreError::Overflow => "amount out of range".to_owned(),
            CoreError::InvalidRate => "invalid exchange rate".to_owned(),
            CoreError::InvalidTaxRate => "invalid tax rate".to_owned(),
            CoreError::UnbalancedEntry { .. } => {
                "total debit must equal total credit in a journal entry".to_owned()
            }
            CoreError::InvalidLine(index) => format!(
                "journal line {index} must have exactly one positive amount, either debit or credit"
            ),
            CoreError::TooFewLines => "a journal entry needs at least two lines".to_owned(),
            CoreError::InvalidQuantity => "invalid quantity".to_owned(),
            CoreError::InvalidAmount => "invalid amount".to_owned(),
            CoreError::InvalidDepreciationRate => "invalid depreciation rate".to_owned(),
            CoreError::InvalidPeriod => "invalid period".to_owned(),
            CoreError::InvalidTaxRegime(reason) => format!("invalid tax regime: {reason}"),
            CoreError::InsufficientStock { .. } => {
                return ApiError::Conflict("insufficient_stock");
            }
            CoreError::IncompatibleUnits => "units cannot be converted".to_owned(),
            CoreError::InexactConversion => {
                "the quantity does not convert exactly; keep this product in g or mL".to_owned()
            }
        };
        ApiError::Validation(message)
    }
}

impl ApiError {
    /// This error, naming the request line (0-based) it is about. An error that already names
    /// one keeps it.
    pub fn at_line(self, line: usize) -> ApiError {
        match self {
            ApiError::AtLine { .. } => self,
            error => ApiError::AtLine {
                line,
                error: Box::new(error),
            },
        }
    }

    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            ApiError::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            ApiError::Unauthenticated => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            ApiError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            ApiError::SetupCodeRequired => (StatusCode::FORBIDDEN, "setup_code_required"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::MethodNotAllowed => (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"),
            ApiError::AlreadyInitialized => (StatusCode::CONFLICT, "already_initialized"),
            ApiError::LastOwner => (StatusCode::CONFLICT, "last_owner"),
            ApiError::Conflict(code) => (StatusCode::CONFLICT, code),
            ApiError::OpeningExists(_) => (StatusCode::CONFLICT, "opening_exists"),
            ApiError::InsufficientStock { .. } => (StatusCode::CONFLICT, "insufficient_stock"),
            ApiError::InsufficientStockAtDate { .. } | ApiError::SerialCostChangedLater { .. } => {
                (StatusCode::CONFLICT, "insufficient_stock_at_date")
            }
            ApiError::SerialUnavailableAtDate { .. } => {
                (StatusCode::CONFLICT, "serial_unavailable_at_date")
            }
            ApiError::Validation(_) => (StatusCode::UNPROCESSABLE_ENTITY, "validation_error"),
            ApiError::BeforeSourceDate(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "before_source_date")
            }
            ApiError::AtLine { error, .. } => error.status_and_code(),
            ApiError::PayloadTooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::NotInitialized => (StatusCode::CONFLICT, "not_initialized"),
            ApiError::FxSourceDisabled => (StatusCode::CONFLICT, "fx_source_disabled"),
            ApiError::FxSourceError => (StatusCode::BAD_GATEWAY, "fx_source_error"),
            ApiError::Busy => (StatusCode::SERVICE_UNAVAILABLE, "server_busy"),
            ApiError::TooManyAttempts { .. } => {
                (StatusCode::TOO_MANY_REQUESTS, "too_many_attempts")
            }
            ApiError::BackupNotSupported => (StatusCode::CONFLICT, "backup_not_supported"),
            ApiError::AlreadyRecorded(_) | ApiError::Backend(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (error, details) = match self {
            ApiError::AtLine { line, error } => (*error, Some(ErrorDetails { line })),
            error => (error, None),
        };
        if let ApiError::Backend(detail) = &error {
            tracing::error!(%detail, "storage backend error");
        }
        if let ApiError::AlreadyRecorded(record) = &error {
            tracing::error!(operation = %record.operation_id, "a retry was not replayed");
        }
        let (status, code) = error.status_and_code();
        let challenge = matches!(error, ApiError::Unauthenticated);
        let retry_after = match &error {
            ApiError::Busy => Some(HeaderValue::from_static("5")),
            // Whole seconds, rounded up so that a retry then is not too early.
            ApiError::TooManyAttempts { retry_after } => {
                let seconds = retry_after.as_millis().div_ceil(1000).max(1);
                Some(HeaderValue::from(
                    u64::try_from(seconds).unwrap_or(u64::MAX),
                ))
            }
            _ => None,
        };
        let body = ErrorBody {
            code: code.to_owned(),
            message: error.to_string(),
            details,
        };
        let mut response = (status, Json(body)).into_response();
        if challenge {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(retry_after) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, retry_after);
        }
        response
    }
}

/// The fallback for requests under `/api/v1` that match no route.
pub async fn not_found() -> ApiError {
    ApiError::NotFound
}

/// The fallback for requests under `/api/v1` whose path exists but not for their HTTP method.
pub async fn method_not_allowed() -> ApiError {
    ApiError::MethodNotAllowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_by_date_are_read_back_from_their_message() {
        let date = NaiveDate::from_ymd_opt(2027, 11, 10).unwrap();
        let name = "Kit on 2026-01-01: 2 available";
        let refused = |cost_changed_on| ApiError::InsufficientStockAtDate {
            product: name.into(),
            date,
            available: Quantity::from_milli(2_500),
            cost_changed_on,
        };
        let stock = refused(None);
        let code = "insufficient_stock_at_date";
        for error in [&stock, &refused(NaiveDate::from_ymd_opt(2027, 12, 1))] {
            assert_eq!(
                MissingAtDate::parse(code, &error.to_string()),
                Some(MissingAtDate::Stock {
                    product: name.into(),
                    date,
                    available: Quantity::from_milli(2_500),
                })
            );
        }
        let serial = "A was not in stock on B";
        let unit = ApiError::SerialUnavailableAtDate {
            serial: serial.into(),
            date,
        };
        assert_eq!(
            MissingAtDate::parse("serial_unavailable_at_date", &unit.to_string()),
            Some(MissingAtDate::Serial {
                serial: serial.into(),
                date,
            })
        );
        let recosted = ApiError::SerialCostChangedLater {
            product: name.into(),
            serial: serial.into(),
            date,
            changed_on: date,
        };
        assert_eq!(MissingAtDate::parse(code, &recosted.to_string()), None);
        assert_eq!(MissingAtDate::parse(code, "something else"), None);
        assert_eq!(MissingAtDate::parse("not_found", &stock.to_string()), None);
    }
    use axum::body::to_bytes;
    use gridflow_core::{Currency, Quantity};

    async fn render(error: ApiError) -> (StatusCode, serde_json::Value) {
        let (status, _, body) = render_with_headers(error).await;
        (status, body)
    }

    async fn render_with_headers(
        error: ApiError,
    ) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
        let response = error.into_response();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, headers, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn every_variant_maps_to_its_status_and_code() {
        let cases = [
            (ApiError::InvalidCredentials, 401, "invalid_credentials"),
            (ApiError::Unauthenticated, 401, "unauthenticated"),
            (ApiError::Forbidden, 403, "forbidden"),
            (ApiError::SetupCodeRequired, 403, "setup_code_required"),
            (ApiError::NotFound, 404, "not_found"),
            (ApiError::MethodNotAllowed, 405, "method_not_allowed"),
            (ApiError::AlreadyInitialized, 409, "already_initialized"),
            (ApiError::LastOwner, 409, "last_owner"),
            (ApiError::Conflict("username_taken"), 409, "username_taken"),
            (
                ApiError::OpeningExists("an opening balance already exists"),
                409,
                "opening_exists",
            ),
            (ApiError::Validation("bad".into()), 422, "validation_error"),
            (ApiError::PayloadTooLarge, 413, "payload_too_large"),
            (ApiError::NotInitialized, 409, "not_initialized"),
            (ApiError::FxSourceDisabled, 409, "fx_source_disabled"),
            (ApiError::FxSourceError, 502, "fx_source_error"),
            (ApiError::Busy, 503, "server_busy"),
            (
                ApiError::TooManyAttempts {
                    retry_after: Duration::ZERO,
                },
                429,
                "too_many_attempts",
            ),
            (ApiError::BackupNotSupported, 409, "backup_not_supported"),
            (ApiError::Backend("boom".into()), 500, "internal_error"),
        ];
        for (error, status, code) in cases {
            let (actual_status, body) = render(error).await;
            assert_eq!(actual_status.as_u16(), status, "{code}");
            assert_eq!(body["code"], code);
            assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
            assert_eq!(body.as_object().unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn too_many_attempts_says_how_many_whole_seconds_to_wait() {
        for (millis, seconds) in [(0, "1"), (1_000, "1"), (1_001, "2"), (900_000, "900")] {
            let error = ApiError::TooManyAttempts {
                retry_after: Duration::from_millis(millis),
            };
            let (_, headers, _) = render_with_headers(error).await;
            assert_eq!(headers[header::RETRY_AFTER], seconds, "{millis}");
        }
    }

    #[tokio::test]
    async fn insufficient_stock_names_the_product_and_the_quantity() {
        let error = ApiError::InsufficientStock {
            product: "USB cable".into(),
            available: Quantity::from_milli(1500),
        };
        let (status, body) = render(error).await;
        assert_eq!(status.as_u16(), 409);
        assert_eq!(body["code"], "insufficient_stock");
        assert_eq!(
            body["message"],
            "insufficient stock for USB cable: 1.5 available"
        );
    }

    #[tokio::test]
    async fn at_line_adds_details() {
        let error = ApiError::InsufficientStock {
            product: "USB cable".into(),
            available: Quantity::from_milli(1500),
        };
        let (status, body) = render(error.at_line(1)).await;
        assert_eq!(status.as_u16(), 409);
        assert_eq!(
            body,
            serde_json::json!({
                "code": "insufficient_stock",
                "message": "insufficient stock for USB cable: 1.5 available",
                "details": { "line": 1 },
            })
        );
    }

    #[tokio::test]
    async fn at_line_does_not_nest() {
        let error = ApiError::Conflict("serial_taken").at_line(2).at_line(5);
        assert!(matches!(
            &error,
            ApiError::AtLine { line: 2, error } if matches!(**error, ApiError::Conflict(_))
        ));
        let (_, body) = render(error).await;
        assert_eq!(body["details"]["line"], 2);
    }

    #[tokio::test]
    async fn before_source_date_is_422() {
        let message = "date must not be before the date of the sale";
        let (status, body) = render(ApiError::BeforeSourceDate(message)).await;
        assert_eq!(status.as_u16(), 422);
        assert_eq!(body["code"], "before_source_date");
        assert_eq!(body["message"], message);
    }

    #[tokio::test]
    async fn errors_without_line_have_no_details_key() {
        let (_, body) = render(ApiError::NotFound).await;
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["code", "message"]);
    }

    #[tokio::test]
    async fn error_maps_to_409_with_date() {
        let date = NaiveDate::from_ymd_opt(2027, 1, 5).unwrap();
        let (_, body) = render(ApiError::InsufficientStockAtDate {
            product: "USB cable".into(),
            date,
            available: Quantity::ZERO,
            cost_changed_on: NaiveDate::from_ymd_opt(2027, 3, 10),
        })
        .await;
        assert_eq!(
            body["message"],
            "insufficient stock for USB cable on 2027-01-05: 0 available; some of its goods \
             cannot be used before 2027-03-10, as a purchase discount or a cost correction \
             changed their cost"
        );
        let (status, body) = render(ApiError::InsufficientStockAtDate {
            product: "USB cable".into(),
            date,
            available: Quantity::from_milli(2500),
            cost_changed_on: None,
        })
        .await;
        assert_eq!(status.as_u16(), 409);
        assert_eq!(body["code"], "insufficient_stock_at_date");
        assert_eq!(
            body["message"],
            "insufficient stock for USB cable on 2027-01-05: 2.5 available"
        );

        let (status, body) = render(ApiError::SerialUnavailableAtDate {
            serial: "SN-1".into(),
            date,
        })
        .await;
        assert_eq!(status.as_u16(), 409);
        assert_eq!(body["code"], "serial_unavailable_at_date");
        assert_eq!(
            body["message"],
            "serial SN-1 was not in stock on 2027-01-05"
        );
    }

    #[tokio::test]
    async fn only_unauthenticated_carries_a_bearer_challenge() {
        let (_, headers, _) = render_with_headers(ApiError::Unauthenticated).await;
        assert_eq!(headers[header::WWW_AUTHENTICATE], "Bearer");
        let others = [
            ApiError::InvalidCredentials,
            ApiError::Forbidden,
            ApiError::NotFound,
            ApiError::NotInitialized,
            ApiError::Backend("x".into()),
        ];
        for error in others {
            let (_, headers, _) = render_with_headers(error).await;
            assert!(headers.get(header::WWW_AUTHENTICATE).is_none());
        }
    }

    #[tokio::test]
    async fn busy_error_maps_to_503() {
        let (status, headers, body) = render_with_headers(ApiError::Busy).await;
        assert_eq!(status.as_u16(), 503);
        assert_eq!(body["code"], "server_busy");
        assert_eq!(
            body["message"],
            "the server is busy with other reports or a backup; try again shortly"
        );
        assert_eq!(headers[header::RETRY_AFTER], "5");
        let (_, headers, _) = render_with_headers(ApiError::NotFound).await;
        assert!(headers.get(header::RETRY_AFTER).is_none());
    }

    #[tokio::test]
    async fn validation_returns_its_message() {
        let (_, body) = render(ApiError::Validation("username must not be empty".into())).await;
        assert_eq!(body["message"], "username must not be empty");
    }

    #[tokio::test]
    async fn backend_detail_is_never_returned() {
        let (_, body) = render(ApiError::Backend("password=hunter2 at /var/db".into())).await;
        assert_eq!(body["message"], "internal error");
        assert!(!body.to_string().contains("hunter2"));
    }

    #[tokio::test]
    async fn store_errors_map_to_api_errors() {
        let cases = [
            (StoreError::NotFound, 404, "not_found"),
            (
                StoreError::Conflict("username_taken"),
                409,
                "username_taken",
            ),
            (StoreError::AlreadyInitialized, 409, "already_initialized"),
            (StoreError::LastOwner, 409, "last_owner"),
            (
                StoreError::Invalid("unbalanced".into()),
                422,
                "validation_error",
            ),
            (StoreError::Backend("x".into()), 500, "internal_error"),
            (StoreError::Unsupported("backup"), 500, "internal_error"),
        ];
        for (error, status, code) in cases {
            let (actual_status, body) = render(ApiError::from(error)).await;
            assert_eq!(actual_status.as_u16(), status);
            assert_eq!(body["code"], code);
        }
    }

    fn core_error_position(error: &CoreError) -> usize {
        match error {
            CoreError::UnknownCurrency(_) => 0,
            CoreError::CurrencyMismatch { .. } => 1,
            CoreError::Overflow => 2,
            CoreError::InvalidRate => 3,
            CoreError::InvalidTaxRate => 4,
            CoreError::UnbalancedEntry { .. } => 5,
            CoreError::InvalidLine(_) => 6,
            CoreError::TooFewLines => 7,
            CoreError::InvalidQuantity => 8,
            CoreError::InvalidAmount => 9,
            CoreError::InvalidDepreciationRate => 10,
            CoreError::InvalidPeriod => 11,
            CoreError::InvalidTaxRegime(_) => 12,
            CoreError::InsufficientStock { .. } => 13,
            CoreError::IncompatibleUnits => 14,
            CoreError::InexactConversion => 15,
        }
    }

    #[tokio::test]
    async fn every_core_error_maps_to_a_status_and_a_fixed_message() {
        let mxn = Currency::parse("MXN").unwrap();
        let usd = Currency::parse("USD").unwrap();
        let cases = [
            (
                CoreError::UnknownCurrency("<b>hunter2</b>".into()),
                "unknown currency code",
            ),
            (
                CoreError::CurrencyMismatch {
                    left: mxn,
                    right: usd,
                },
                "currencies do not match",
            ),
            (CoreError::Overflow, "amount out of range"),
            (CoreError::InvalidRate, "invalid exchange rate"),
            (CoreError::InvalidTaxRate, "invalid tax rate"),
            (
                CoreError::UnbalancedEntry {
                    debit: 100,
                    credit: 99,
                },
                "total debit must equal total credit in a journal entry",
            ),
            (
                CoreError::InvalidLine(2),
                "journal line 2 must have exactly one positive amount, either debit or credit",
            ),
            (
                CoreError::TooFewLines,
                "a journal entry needs at least two lines",
            ),
            (CoreError::InvalidQuantity, "invalid quantity"),
            (CoreError::InvalidAmount, "invalid amount"),
            (
                CoreError::InvalidDepreciationRate,
                "invalid depreciation rate",
            ),
            (CoreError::InvalidPeriod, "invalid period"),
            (
                CoreError::InvalidTaxRegime("custom requires a basis"),
                "invalid tax regime: custom requires a basis",
            ),
            (CoreError::IncompatibleUnits, "units cannot be converted"),
            (
                CoreError::InexactConversion,
                "the quantity does not convert exactly; keep this product in g or mL",
            ),
        ];
        let out_of_stock = CoreError::InsufficientStock {
            available: Quantity::from_milli(4500),
        };
        let mut positions: Vec<usize> = cases
            .iter()
            .map(|(error, _)| core_error_position(error))
            .chain([core_error_position(&out_of_stock)])
            .collect();
        positions.sort_unstable();
        assert_eq!(
            positions,
            (0..=cases.len()).collect::<Vec<_>>(),
            "every CoreError variant needs exactly one case"
        );
        for (error, message) in cases {
            let (status, body) = render(ApiError::from(error)).await;
            assert_eq!(status.as_u16(), 422, "{message}");
            assert_eq!(body["code"], "validation_error");
            assert_eq!(body["message"], message);
            assert!(!body.to_string().contains("hunter2"));
        }
        let (status, body) = render(ApiError::from(out_of_stock)).await;
        assert_eq!(status.as_u16(), 409);
        assert_eq!(body["code"], "insufficient_stock");
        assert_eq!(
            body["message"],
            "the request conflicts with existing data (insufficient_stock)"
        );
    }

    #[tokio::test]
    async fn core_unit_errors_are_422() {
        let cases = [
            (CoreError::IncompatibleUnits, "units cannot be converted"),
            (
                CoreError::InexactConversion,
                "the quantity does not convert exactly; keep this product in g or mL",
            ),
        ];
        for (error, message) in cases {
            let (status, body) = render(ApiError::from(error)).await;
            assert_eq!(status.as_u16(), 422, "{message}");
            assert_eq!(body["code"], "validation_error");
            assert_eq!(body["message"], message);
        }
    }

    #[tokio::test]
    async fn an_invalid_store_input_returns_its_message() {
        let (_, body) = render(ApiError::from(StoreError::Invalid(
            "a journal entry needs at least two lines".into(),
        )))
        .await;
        assert_eq!(body["message"], "a journal entry needs at least two lines");
    }
}
