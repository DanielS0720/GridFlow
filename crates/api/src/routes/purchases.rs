//! `/api/v1/purchases`: buying goods for stock.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::Warning;
use crate::ops::purchase::{PurchaseRequest, purchase};
use crate::routes::operations::OperationDetailDto;

/// A recorded operation and the warnings it raised.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PostedOperationResponse {
    pub operation: OperationDetailDto,
    /// Empty when there is nothing to point out.
    pub warnings: Vec<Warning>,
}

/// Records a purchase of goods for stock. Owners and bookkeepers only.
///
/// Each line adds stock at its base-currency subtotal: a FIFO layer, or for a serial-tracked
/// product one unit per serial number, the subtotal split evenly over them. The entry debits
/// Inventory and pending input VAT and credits Accounts payable, and a payable open item is
/// created for the total. A cash purchase also pays that item in full from the money account in
/// the same entry; paying a foreign-currency purchase from a base-currency account books the
/// difference to the carrying value as an exchange gain or loss, and moves the VAT from pending
/// to paid.
#[utoipa::path(
    post,
    path = "/purchases",
    tag = "purchases",
    security(("bearer" = [])),
    request_body = PurchaseRequest,
    responses(
        (status = 201, description = "The purchase was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), a unit in stock or sold already has a serial number (`serial_taken`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities, prices, tax, serial numbers, the currency and rate, the payment, an unknown or inactive product, contact or money account, a date before the opening balance, or a body that is not the expected JSON (`validation_error`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_purchase(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiJson(request): ApiJson<PurchaseRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = purchase(&state.store, user.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}
