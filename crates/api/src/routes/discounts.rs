//! `/api/v1/sale-discounts` and `/api/v1/purchase-discounts`: credit notes on a sale or a
//! purchase, with no goods moving.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::discount::{DiscountRequest, purchase_discount, sale_discount};
use crate::routes::purchases::PostedOperationResponse;

/// Records a discount on a sale. Owners and bookkeepers only.
///
/// The discount is its own operation, in the sale's currency and at the sale's rate, with
/// `related_id` set to the sale; the sale may be in a closed period as long as the discount's
/// date is not. Each line names a sale line (`source_line_no`) and the `subtotal` taken off it;
/// its tax follows the sale line's tax treatment and its base values are converted at the sale's
/// rate. A line's discounts and returns together never exceed its subtotal; the one that uses it
/// up takes exactly what is left of its tax and base values. Revenue is debited under the line's
/// category; no goods or cost move. The sale's receivable is reduced first, taking its pending
/// VAT off pending output VAT; whatever exceeds what is still owed is refunded from
/// `refund_account_id`, taking its VAT off collected output VAT. Later returns of the line share
/// what discounts left. `warnings` holds a `negative_balance` warning when the refund leaves
/// `refund_account_id` below zero.
#[utoipa::path(
    post,
    path = "/sale-discounts",
    tag = "sale-discounts",
    security(("bearer" = [])),
    request_body = DiscountRequest,
    responses(
        (status = 201, description = "The discount was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), the sale is cancelled (`already_cancelled`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, subtotals that are not positive or exceed what earlier discounts and returns left of the line, an unknown sale or one that is not a sale, an unknown, inactive or other-currency refund account or a missing one when a refund is due, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the sale (`before_source_date`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_sale_discount(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiJson(request): ApiJson<DiscountRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = sale_discount(&state.store, user.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}

/// Records a discount on a purchase. Owners and bookkeepers only.
///
/// The discount is its own operation, in the purchase's currency and at the purchase's rate,
/// with `related_id` set to the purchase; the purchase may be in a closed period as long as the
/// discount's date is not. Lines, tax, base values and the per-line limit work as for sale
/// discounts. Where the discount's base subtotal goes depends on the line's goods: if the line's
/// layer is untouched (nothing sold or returned from it), its cost goes down by the discount;
/// if all the line's serial-tracked units are still in stock, each unit's cost goes down by its
/// share, in proportion to its cost; either way Inventory is credited. Otherwise, and for
/// services, Cost of sales is credited (§7.7). The purchase's payable is reduced first, taking
/// its pending VAT off pending input VAT; whatever exceeds what is still owed is refunded into
/// `refund_account_id`, taking its VAT off paid input VAT. `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/purchase-discounts",
    tag = "purchase-discounts",
    security(("bearer" = [])),
    request_body = DiscountRequest,
    responses(
        (status = 201, description = "The discount was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), the purchase is cancelled (`already_cancelled`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, subtotals that are not positive or exceed what earlier discounts and returns left of the line, an unknown purchase or one that is not a purchase, an unknown, inactive or other-currency refund account or a missing one when a refund is due, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the purchase (`before_source_date`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_purchase_discount(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiJson(request): ApiJson<DiscountRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = purchase_discount(&state.store, user.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}
