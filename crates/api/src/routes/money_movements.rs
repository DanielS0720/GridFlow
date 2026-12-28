//! `/api/v1/transfers`, `/api/v1/owner-contributions` and `/api/v1/owner-withdrawals`: money
//! that moves between money accounts or in and out of the business, outside the income statement.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::money::{
    OwnerMovementRequest, TransferRequest, owner_contribution, owner_withdrawal, transfer,
};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Moves money from one money account to another. Owners and bookkeepers only.
///
/// Both accounts must be active and different. When they are in the same currency
/// `amount_received` is left out and the account receives `amount_sent`; otherwise it is required.
/// The base value `B` of the transfer is `amount_sent` when the sending account is in the base
/// currency, `amount_received` when only the receiving account is (so a base-currency account
/// always holds the same amount in its own currency and in the base currency), and `amount_sent`
/// converted at `rate` when neither is. `rate` is required only in that last case and refused
/// otherwise. The entry debits the receiving account and credits the sending one for `B`, so a
/// transfer never posts an exchange gain or loss and does not touch the income statement; the
/// receiving account's movement records `amount_received` in its own currency with base value
/// `B`. The operation's currency is the sending account's, and it has a rate only when `rate`
/// was given. `warnings` holds a `negative_balance` warning when the transfer leaves the sending
/// account below zero, and a `rate_deviation` warning when the accounts are in different
/// currencies and the rate of the foreign currency (the one the amounts imply, or `rate` when
/// both are foreign) is more than 10 % away from the last rate recorded for it on or before the
/// date, if any; overdrafts and odd rates exist, so the transfer is recorded anyway.
#[utoipa::path(
    post,
    path = "/transfers",
    tag = "transfers",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = TransferRequest,
    responses(
        (status = 201, description = "The transfer was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the same account on both sides, an unknown or inactive money account, the amounts, the received amount (required between currencies, refused within one), the rate (required only when neither account is in the base currency), the memo, a date before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_transfer(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<TransferRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = transfer(&state.store, actor, request).await;
    recorded(&state.store, result).await
}

/// Records money the owner puts into a money account. Owners and bookkeepers only.
///
/// The base value is `amount` when the account is in the base currency (`rate` is refused) and
/// `amount` converted at `rate` otherwise (`rate` is required). The entry debits the money
/// account and credits Owner equity; it does not touch the income statement. The operation's
/// currency is the account's. `warnings` is always empty.
#[utoipa::path(
    post,
    path = "/owner-contributions",
    tag = "owner-contributions",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = OwnerMovementRequest,
    responses(
        (status = 201, description = "The contribution was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: an unknown or inactive money account, the amount, the rate, the memo, a date before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_owner_contribution(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<OwnerMovementRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = owner_contribution(&state.store, actor, request).await;
    recorded(&state.store, result).await
}

/// Records money the owner takes out of a money account. Owners and bookkeepers only.
///
/// Works like a contribution in the other direction: the entry credits the money account and
/// debits Owner equity, for the same base value. Nothing stops a withdrawal from taking an
/// account below zero: `warnings` then holds a `negative_balance` warning for it.
#[utoipa::path(
    post,
    path = "/owner-withdrawals",
    tag = "owner-withdrawals",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = OwnerMovementRequest,
    responses(
        (status = 201, description = "The withdrawal was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: an unknown or inactive money account, the amount, the rate, the memo, a date before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_owner_withdrawal(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<OwnerMovementRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = owner_withdrawal(&state.store, actor, request).await;
    recorded(&state.store, result).await
}
