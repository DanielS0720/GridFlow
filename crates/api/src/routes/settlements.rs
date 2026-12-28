//! `/api/v1/collections` and `/api/v1/payments`: settling open items from a money account.

use axum::extract::State;

use crate::AppState;
use crate::auth::extract::Writer;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::settlement::{SettlementRequest, collection, payment};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// Collects receivables from a money account. Owners and bookkeepers only.
///
/// One collection settles 1 to 100 receivables of one currency, each for part or all of what is
/// outstanding. The money account is in that currency (`amount` is the sum of the allocations and
/// `rate` the day's rate to the base currency, required for a foreign currency) or in the base
/// currency (`amount` is the base value received, `rate` is refused). For each allocation the
/// entry debits the money account for its share of the base value received and credits Accounts
/// receivable for the base value the allocation was carried at; the difference is a realized
/// exchange gain or loss, and the VAT moves from pending to collected in proportion to what was
/// settled, so the last collection of an invoice clears everything exactly. The operation's
/// currency is the money account's and its contact is the items' contact when they all share
/// one. `warnings` holds a `rate_deviation` warning when the rate of a foreign currency, `rate`
/// or the one that `amount` implies for what the allocations settle, is more than 10 % away from
/// the last rate recorded for that currency on or before the date; the collection is recorded
/// anyway.
#[utoipa::path(
    post,
    path = "/collections",
    tag = "collections",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = SettlementRequest,
    responses(
        (status = 201, description = "The collection was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the allocations (count, repeated, over what is outstanding), an unknown, cancelled or settled open item or one that is not a receivable, items in different currencies, an unknown or inactive money account or one in a third currency, the amount, the rate, the memo, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the date of any document it settles (`before_source_date`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_collection(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<SettlementRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = collection(&state.store, actor, request).await;
    recorded(&state.store, result).await
}

/// Pays payables from a money account. Owners and bookkeepers only.
///
/// Works like a collection, in the other direction: the entry credits the money account for each
/// allocation's share of the base value paid and debits Accounts payable for the base value the
/// allocation was carried at; the difference is a realized exchange gain (paid less than
/// carried) or loss, and the VAT moves from pending to paid input VAT. Paying a foreign-currency
/// payable from a base-currency account takes `amount` as the base value paid and refuses `rate`.
/// `warnings` holds a `negative_balance` warning when the payment leaves the money account below
/// zero, and a `rate_deviation` warning when the rate of a foreign currency, `rate` or the one
/// that `amount` implies for what the allocations settle, is more than 10 % away from the last
/// rate recorded for that currency on or before the date; overdrafts and odd rates exist, so the
/// payment is recorded anyway.
#[utoipa::path(
    post,
    path = "/payments",
    tag = "payments",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = SettlementRequest,
    responses(
        (status = 201, description = "The payment was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the allocations (count, repeated, over what is outstanding), an unknown, cancelled or settled open item or one that is not a payable, items in different currencies, an unknown or inactive money account or one in a third currency, the amount, the rate, the memo, a date before the opening balance, or a body that is not the expected JSON (`validation_error`); or the date is before the date of any document it settles (`before_source_date`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_payment(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<SettlementRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = payment(&state.store, actor, request).await;
    recorded(&state.store, result).await
}
