//! `/api/v1/periods`: closing accounting periods (spec §7.7).

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::Actor;
use crate::ops::close::close_period as close;

/// The period to close.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClosePeriodRequest {
    /// The last day of the last month to close: a month end that is not after today (the
    /// server's UTC date), is after `closed_through` and is not before the opening balance.
    #[schema(example = "2027-03-31")]
    pub through: NaiveDate,
}

/// What a period close did.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ClosePeriodResponse {
    /// The new last day of the closed periods: the request's `through`.
    pub closed_through: NaiveDate,
    /// The `depreciation` operations posted for the months being closed, by asset in the order
    /// the assets were bought and, within an asset, oldest month first; each can be read at
    /// `GET /operations/{id}`. Empty when no asset needed depreciation.
    pub depreciation_operations: Vec<Uuid>,
}

/// Closes every period through the month end `through`, which cannot be later than today. Owners
/// only.
///
/// In one transaction it posts the depreciation every active fixed asset still needs through
/// `through` (one `depreciation` operation per asset and month, dated at the month end) and then
/// stores `through` as the settings' `closed_through`, so it is all or nothing. Closing is
/// cumulative: closing March closes every earlier month. From then on an operation dated on or
/// before `closed_through` is refused with `409 period_closed`, and cancelling an operation from a
/// closed period posts the reversal on the request date. There is no reopening.
///
/// The close waits for every operation being recorded at that moment, which then belongs to the
/// closed period, and operations that start after it see the new `closed_through`: no operation
/// is ever recorded inside a period after it was closed. Answers `200`, not `201`, because the
/// result is the new state of the settings rather than a new resource; the depreciation it posted
/// is listed by id.
#[utoipa::path(
    post,
    path = "/periods/close",
    tag = "periods",
    security(("bearer" = [])),
    request_body = ClosePeriodRequest,
    responses(
        (status = 200, description = "The periods were closed", body = ClosePeriodResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "A month of depreciation to post is already in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "`through` is not the last day of a month, is after today, is not after the last closed period or is before the opening balance, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn close_period(
    State(state): State<AppState>,
    OwnerOnly(owner): OwnerOnly,
    ApiJson(request): ApiJson<ClosePeriodRequest>,
) -> Result<Json<ClosePeriodResponse>, ApiError> {
    let today = state.clock.today();
    let actor = Actor {
        user_id: owner.user.id,
        key: None,
    };
    let closed = close(&state.store, actor, request.through, today).await?;
    Ok(Json(ClosePeriodResponse {
        closed_through: closed.closed_through,
        depreciation_operations: closed.depreciation_ids,
    }))
}
