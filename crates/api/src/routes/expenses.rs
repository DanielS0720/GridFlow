//! `/api/v1/expenses`: costs, fees and taxes.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::ops::expense::{ExpenseRequest, expense};
use crate::routes::purchases::PostedOperationResponse;

/// Records an expense. Owners and bookkeepers only.
///
/// Each line posts its subtotal to the system account of its category's level (cost of sales,
/// operating expenses, other expenses or income tax) under that category, and the expense's VAT
/// to pending input VAT; the entry credits Accounts payable for the total, and a payable open
/// item is created for it. A cash expense also pays that item in full from the money account in
/// the same entry, and moves the VAT from pending to paid; paying a foreign-currency expense from
/// a base-currency account books the difference to the carrying value as an exchange gain or
/// loss. `warnings` holds a `negative_balance` warning when a cash expense leaves the money
/// account below zero.
#[utoipa::path(
    post,
    path = "/expenses",
    tag = "expenses",
    security(("bearer" = [])),
    request_body = ExpenseRequest,
    responses(
        (status = 201, description = "The expense was recorded", body = PostedOperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: lines, descriptions, subtotals, tax, the currency and rate, the payment, an unknown or inactive category, contact or money account, a category that is not of an expense level, a date before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_expense(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiJson(request): ApiJson<ExpenseRequest>,
) -> Result<(StatusCode, Json<PostedOperationResponse>), ApiError> {
    let (detail, warnings) = expense(&state.store, user.user.id, request).await?;
    Ok((
        StatusCode::CREATED,
        Json(PostedOperationResponse {
            operation: detail.into(),
            warnings,
        }),
    ))
}
