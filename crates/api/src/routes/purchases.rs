//! `/api/v1/purchases`: buying goods for stock.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_store::Store;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording, Replayed};
use crate::ops::purchase::{PurchaseRequest, purchase};
use crate::ops::{Actor, Posted, Warning, replay};
use crate::routes::operations::OperationDetailDto;

/// A recorded operation and the warnings it raised.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PostedOperationResponse {
    pub operation: OperationDetailDto,
    /// Empty when there is nothing to point out.
    pub warnings: Vec<Warning>,
}

/// The answer of a route that records an operation.
pub type RecordedResponse = (StatusCode, Replayed, Json<PostedOperationResponse>);

/// Answers with the operation `result` recorded, or the one a retry had already recorded.
pub(crate) async fn recorded(
    store: &Arc<dyn Store>,
    result: Result<Posted, ApiError>,
) -> Result<RecordedResponse, ApiError> {
    let ((detail, warnings), replayed) = replay(store, result).await?;
    Ok((
        StatusCode::CREATED,
        Replayed(replayed),
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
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
    params(IdempotencyHeader),
    request_body = PurchaseRequest,
    responses(
        (status = 201, description = "The purchase was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), a unit in stock or sold already has a serial number (`serial_taken`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities, prices, tax, serial numbers, the currency and rate, the payment, an unknown or inactive product, contact or money account, a date before the opening balance, or a body that is not the expected JSON (`validation_error`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_purchase(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<PurchaseRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = purchase(&state.store, actor, request).await;
    recorded(&state.store, result).await
}
