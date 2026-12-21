//! `/api/v1/opening`: the opening balance of a business that already exists (spec §7.7).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::opening::{OpeningRequest, opening};
use crate::routes::purchases::PostedOperationResponse;

/// Records the opening balance: the money, stock, receivables, payables and fixed assets the
/// business already has on `date`. Owners only.
///
/// It is one `opening` operation. Stock becomes FIFO layers at the cost given, or serial units
/// with their own costs; each receivable and payable becomes an open item (`original` and
/// `outstanding` are the amount, carried at its base-currency value with its pending VAT); each
/// money balance becomes a money movement; each asset is active, depreciated through the opening
/// date's month end, so its next depreciation is the following month. The entry carries every
/// balance (assets as debits, liabilities as credits) and posts the difference to opening balance
/// equity. The opening does not count as income or VAT.
///
/// Only one opening can be active, and it must come before every other operation: while one is
/// active, or once any other operation has been recorded, the request is refused with
/// `409 opening_exists`. Cancelling the opening (`POST /operations/{id}/cancel`) allows a new one
/// while nothing else has been recorded. Every later operation must be dated on or after the
/// opening's date. `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/opening",
    tag = "opening",
    security(("bearer" = [])),
    request_body = OpeningRequest,
    responses(
        (status = 201, description = "The opening balance was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "An opening is already active or another operation was recorded first (`opening_exists`), the date is in a closed period (`period_closed`), a unit in stock or sold already has a serial number (`serial_taken`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`", body = ErrorBody),
        (status = 422, description = "A field is invalid: no balance at all, amounts, quantities, costs, serial numbers, currencies and rates, pending VAT above the amount, asset rates and dates, an unknown or inactive money account, contact or product, a service in stock, or a body that is not the expected JSON (`validation_error`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_opening(
    State(state): State<AppState>,
    OwnerOnly(owner): OwnerOnly,
    ApiJson(request): ApiJson<OpeningRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = opening(&state.store, owner.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}
