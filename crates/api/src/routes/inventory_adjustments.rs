//! `/api/v1/inventory-adjustments`: shrinkage and physical-count differences.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::adjustment::{AdjustmentRequest, adjust};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Records an adjustment of the stock on hand. Owners and bookkeepers only.
///
/// Every amount is in the base currency and there is no tax, contact or open item. A line with
/// `direction` `out` takes goods out of stock like a sale does: FIFO across the product's
/// layers, oldest first, or for a serial-tracked product the cost of each named unit, which then
/// counts as written off. Several lines of one product take in turn from what the earlier lines
/// left. The cost is recorded on the line as `cost_base`; `shrinkage` posts it to Shrinkage and a
/// `count` shortage to Other expenses, against Inventory. A `count` line with `direction` `in`
/// is a surplus found: it adds a layer, or one new unit per serial number with the value split
/// evenly, worth `value_base`, and posts that value to Inventory against Other income; it is
/// recorded on the line as `subtotal_base`. A `value_base` of zero is allowed, but an adjustment
/// whose lines are all worth zero posts nothing and is refused. `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/inventory-adjustments",
    tag = "inventory-adjustments",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = AdjustmentRequest,
    responses(
        (status = 201, description = "The adjustment was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), a product has less in stock than the lines take out (`insufficient_stock`, naming the product and the quantity available), the layers dated on or before the adjustment have less to spare on it than it takes out, although stock dated later or brought back by a later cancellation would cover it, or as a later discount or cost correction changed the cost of some of it (`insufficient_stock_at_date`), a serial number going out is unknown or not in stock (`serial_unavailable`) or came in, or was brought back by a cancellation, only after the adjustment's date (`serial_unavailable_at_date`), a serial number coming in is already held by a unit in stock or sold (`serial_taken`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities, kinds and directions (`shrinkage` only goes out), `value_base` (required and not negative coming in, refused going out), serial numbers, an unknown, inactive or service product, an adjustment worth nothing, a date before the opening balance, or a body that is not the expected JSON (`validation_error`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_inventory_adjustment(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<AdjustmentRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = adjust(&state.store, actor, request).await;
    recorded(&state.store, result.map(|detail| (detail, Vec::new()))).await
}
