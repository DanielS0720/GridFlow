//! `/api/v1/production-orders`: raw materials turned into finished goods.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::production::{ProductionRequest, produce};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Records a production order: "I made N units of this product". Owners and bookkeepers only.
///
/// The inputs leave stock like in a sale: FIFO across each product's layers, oldest first. The
/// finished goods enter as one layer worth exactly what the inputs cost, so normal waste is part
/// of their cost, and the entry moves that value within Inventory: the income statement does not
/// change until the goods are sold or written off. Without `inputs` the order uses the product's
/// recipe scaled to `quantity`. Line 0 of the operation is the output (`production_role`
/// `output`) and the inputs follow, each with its quantity in the product's own unit and its cost
/// as `cost_base`. An order whose inputs are all worth zero posts nothing and is refused.
/// `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/production-orders",
    tag = "production",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = ProductionRequest,
    responses(
        (status = 201, description = "The order was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), an input has less in stock than the order uses (`insufficient_stock`, naming the product and the quantity available), the layers dated on or before the order have less to spare on it than it uses, although stock dated later or brought back by a later cancellation would cover it, or as a later discount or cost correction changed the cost of some of it (`insufficient_stock_at_date`), or the business has not been set up yet (`not_initialized`). A stock error names its input in `details.line`, the 0-based index in `inputs` or, without them, in the recipe. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the product made (an unknown or inactive one, one that is not a finished good or is serial tracked), its quantity, no `inputs` for a product without a recipe, an order whose inputs are worth nothing, a date before the opening balance, or a body that is not the expected JSON (`validation_error`). An input that is inactive, a service, resale goods, serial tracked, repeated or the product itself, a quantity of zero, one that scales down to nothing, and a unit that is blank or does not convert exactly name their line in `details.line`. Also when the recipe kept changing while the order was being recorded: try again", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_production_order(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<ProductionRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = produce(&state.store, actor, request).await;
    recorded(&state.store, result.map(|detail| (detail, Vec::new()))).await
}
