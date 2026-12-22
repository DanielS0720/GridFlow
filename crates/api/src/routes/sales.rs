//! `/api/v1/sales`: selling goods and services.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::sale::{SaleRequest, sale};
use crate::routes::purchases::PostedOperationResponse;

/// Records a sale of goods and services. Owners and bookkeepers only.
///
/// Each line posts its subtotal to Revenue under the product's revenue category, and the sale's
/// VAT to pending output VAT; the entry debits Accounts receivable for the total, and a
/// receivable open item is created for it. A product line takes its cost out of stock: FIFO
/// across the product's layers, oldest first, or for a serial-tracked product the cost of each
/// named unit, which then counts as sold. The cost is posted to Cost of sales against Inventory
/// and recorded on the line as `cost_base`; a service has no cost. A cash sale also collects
/// that item in full into the money account in the same entry, and moves the VAT from pending to
/// collected. `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/sales",
    tag = "sales",
    security(("bearer" = [])),
    request_body = SaleRequest,
    responses(
        (status = 201, description = "The sale was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), a product has less in stock than the sale needs (`insufficient_stock`, naming the product and the quantity available), the layers dated on or before the sale have less to spare on it than it needs, although stock dated later or brought back by a later cancellation would cover it (`insufficient_stock_at_date`, naming the product, the date and the quantity available on it), a serial number is unknown or not in stock (`serial_unavailable`) or came in, or was brought back by a cancellation, only after the sale's date (`serial_unavailable_at_date`), or the business has not been set up yet (`not_initialized`). A stock or serial number error names its line in `details.line`", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, quantities, prices, tax, serial numbers, the currency and rate, the payment, an unknown or inactive product, contact or money account, a date before the opening balance, or a body that is not the expected JSON (`validation_error`). A serial number error names its line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_sale(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiJson(request): ApiJson<SaleRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = sale(&state.store, user.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}
