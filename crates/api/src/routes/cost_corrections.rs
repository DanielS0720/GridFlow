//! `/api/v1/opening/cost-corrections`: the right cost of what is left of the opening's stock.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::cost_correction::{CostCorrectionRequest, correct_opening_cost};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Corrects the cost of what is left of stock lines of the active opening. Owners only.
///
/// Each line states what the whole opening line should have cost (`cost_base`), or for a
/// serial-tracked product what one unit should have cost. What is left gets its share:
/// `cost_base` times the quantity left, divided by the quantity loaded, rounded half away from
/// zero. Example: 10 kg loaded at 0, of which 4 were sold, corrected to 180.00: the 6 kg left are
/// worth 108.00, and the sale keeps its cost of 0.
///
/// It is one `cost_correction` operation whose `related_id` is the opening. The entry posts the
/// difference to Inventory against opening balance equity, so it is neither income nor an
/// expense, and no report before `date` changes. Each recorded line has the quantity left, its new
/// cost in `cost_base` and the difference as its amounts. Products already made with the goods
/// keep their cost.
///
/// Afterwards, sales and other exits dated before `date` cannot use the corrected goods: they take
/// others or are refused (`409 insufficient_stock_at_date`). The opening cannot be cancelled until
/// its corrections are. A correction can be cancelled
/// (`POST /operations/{id}/cancel`) while its goods are exactly as it left them.
/// `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/opening/cost-corrections",
    tag = "opening",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = CostCorrectionRequest,
    responses(
        (status = 201, description = "The cost correction was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "There is no active opening (`no_opening`), nothing is left of a line or a unit is not in stock (`layer_consumed`), the date is before the last day the goods were used, came back or changed cost (`insufficient_stock_at_date`, or `serial_unavailable_at_date` for a unit that came back later), the date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). An error about one line names it in `details.line`. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: an unknown or repeated line, a missing, unknown or unexpected serial number, a negative cost, no line that changes a cost, a date before the opening, or a body that is not the expected JSON (`validation_error`). An error about one line names it in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_cost_correction(
    State(state): State<AppState>,
    OwnerOnly(owner): OwnerOnly,
    Recording { key, request }: Recording<CostCorrectionRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: owner.user.id,
        key,
    };
    let result = correct_opening_cost(&state.store, actor, request).await;
    recorded(&state.store, result).await
}
