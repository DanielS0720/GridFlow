//! `/api/v1/customer-returns` and `/api/v1/supplier-returns`: goods coming back from a sale or
//! going back from a purchase.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::returns::{
    CustomerReturnRequest, SupplierReturnRequest, customer_return, supplier_return,
};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Records goods a customer returns from a sale. Owners and bookkeepers only.
///
/// The return is its own operation, in the sale's currency and at the sale's rate, with
/// `related_id` set to the sale; the sale may be in a closed period as long as the return's date
/// is not. Each line names a sale line (`source_line_no`) and takes back its share of that line's
/// subtotal and tax left after earlier returns and discounts, and of its cost left after earlier
/// returns, by the quantity earlier returns left; the return that takes the last unit gets exactly
/// what is left, so returns and discounts on a line add up exactly to the line. Revenue is debited under the line's category and the cost goes
/// from Cost of sales back to Inventory: goods without serial numbers come back as a new FIFO
/// layer dated on the return at their original cost, serial-tracked units come back in stock at
/// the cost they left with, and services move no stock. The sale's receivable is reduced first,
/// taking its pending VAT off pending output VAT; whatever exceeds what is still owed is refunded
/// from `refund_account_id`, taking its VAT off collected output VAT. `warnings` holds a
/// `negative_balance` warning when the refund leaves `refund_account_id` below zero.
#[utoipa::path(
    post,
    path = "/customer-returns",
    tag = "customer-returns",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = CustomerReturnRequest,
    responses(
        (status = 201, description = "The return was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), the sale is cancelled (`already_cancelled`), a serial-tracked unit was already returned or is not sold (`serial_unavailable`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities above what is left to return, serial numbers that are not units of the line, an unknown sale or one that is not a sale, an unknown, inactive or other-currency refund account or a missing one when a refund is due, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the sale (`before_source_date`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_customer_return(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<CustomerReturnRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = customer_return(&state.store, actor, request).await;
    recorded(&state.store, result).await
}

/// Records goods sent back to the supplier of a purchase. Owners and bookkeepers only.
///
/// The return is its own operation, in the purchase's currency and at the purchase's rate, with
/// `related_id` set to the purchase; the purchase may be in a closed period as long as the
/// return's date is not. Each line names a purchase line (`source_line_no`) and takes back its
/// share of that line's subtotal and tax left after earlier returns and discounts, as for
/// customer returns. Goods without serial numbers leave the purchase line's
/// own layer at its remaining unit cost (`409 layer_consumed` if the layer has less left,
/// `409 insufficient_stock_at_date` if it has enough only with goods that a cancellation dated
/// after the return brought back, or if a discount, or its cancellation, changed the cost of the
/// goods after that date);
/// serial-tracked units must be in stock and become `returned`. Inventory is credited with that
/// cost and any difference to the returned subtotal goes to Cost of sales. The purchase's payable
/// is reduced first, taking its pending VAT off pending input VAT; whatever exceeds what is still
/// owed is refunded into `refund_account_id`, taking its VAT off paid input VAT. `warnings` is
/// always empty.
#[utoipa::path(
    post,
    path = "/supplier-returns",
    tag = "supplier-returns",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = SupplierReturnRequest,
    responses(
        (status = 201, description = "The return was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), the purchase is cancelled (`already_cancelled`), the purchase line's layer has less left than the return (`layer_consumed`) or has enough only with goods that a later cancellation brought back, or a discount changed the cost of the goods after the return's date (`insufficient_stock_at_date`), a serial-tracked unit is not in stock (`serial_unavailable`) or came back into stock only after the return's date (`serial_unavailable_at_date`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`. The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities above what is left to return, serial numbers that are not units of the line, an unknown purchase or one that is not a purchase, an unknown, inactive or other-currency refund account or a missing one when a refund is due, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the purchase (`before_source_date`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_supplier_return(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<SupplierReturnRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = supplier_return(&state.store, actor, request).await;
    recorded(&state.store, result).await
}
