//! `/api/v1/fixed-assets`: buying, depreciating and disposing of fixed assets (spec §7.9).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::NaiveDate;
use gridflow_core::AssetCategory;
use gridflow_store::{AssetStatus, FixedAsset};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiPath, IdempotencyHeader, Recording, Replayed};
use crate::ops::asset::{AssetPurchaseRequest, DisposalRequest, asset_purchase, dispose};
use crate::ops::{Actor, Warning, replay_disposal};
use crate::routes::operations::OperationDetailDto;
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// A fixed asset with its cost, accumulated depreciation and book value, all in minor units of
/// the base currency.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct FixedAssetDto {
    pub id: Uuid,
    pub name: String,
    /// `computer`, `furniture`, `machinery`, `vehicle` or `other`.
    #[schema(value_type = String, example = "computer")]
    pub category: AssetCategory,
    /// What it cost before tax.
    pub cost_base: i64,
    /// The straight-line annual depreciation rate in basis points.
    pub annual_rate_bp: u32,
    pub in_service_date: NaiveDate,
    /// The month end of the last depreciation posted, `null` before the first one.
    pub depreciated_through: Option<NaiveDate>,
    /// The depreciation posted so far.
    pub accumulated_base: i64,
    /// `cost_base - accumulated_base`.
    pub book_value_base: i64,
    /// `active`, `disposed` or `cancelled` (its purchase was cancelled).
    #[schema(value_type = String, example = "active")]
    pub status: AssetStatus,
    /// The `asset_purchase` operation that bought it, or the `opening` that loaded it.
    pub operation_id: Uuid,
    /// The `asset_disposal` operation, while it is disposed.
    pub disposal_operation_id: Option<Uuid>,
}

impl From<FixedAsset> for FixedAssetDto {
    fn from(asset: FixedAsset) -> Self {
        FixedAssetDto {
            id: asset.id,
            name: asset.name,
            category: asset.category,
            cost_base: asset.cost_base,
            annual_rate_bp: asset.annual_rate_bp,
            in_service_date: asset.in_service_date,
            depreciated_through: asset.depreciated_through,
            accumulated_base: asset.accumulated_base,
            book_value_base: asset.cost_base - asset.accumulated_base,
            status: asset.status,
            operation_id: asset.operation_id,
            disposal_operation_id: asset.disposal_operation_id,
        }
    }
}

/// Every fixed asset.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct FixedAssetsResponse {
    pub fixed_assets: Vec<FixedAssetDto>,
}

/// A recorded disposal and the depreciation it posted first.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DisposalResponse {
    /// The `asset_disposal` operation.
    pub operation: OperationDetailDto,
    /// The `depreciation` operations posted before the disposal for the months still due, oldest
    /// first; each can be read at `GET /operations/{id}`.
    pub depreciation_operation_ids: Vec<Uuid>,
    /// Empty when there is nothing to point out.
    pub warnings: Vec<Warning>,
}

/// Lists every fixed asset, disposed and cancelled ones included, in the order they were bought.
/// Any signed-in user can read them.
#[utoipa::path(
    get,
    path = "/fixed-assets",
    tag = "fixed-assets",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The fixed assets", body = FixedAssetsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_fixed_assets(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<FixedAssetsResponse>, ApiError> {
    let assets = state.store.list_fixed_assets().await?;
    Ok(Json(FixedAssetsResponse {
        fixed_assets: assets.into_iter().map(Into::into).collect(),
    }))
}

/// Records the purchase of a fixed asset. Owners and bookkeepers only.
///
/// The asset's cost is the base-currency value of `subtotal`. The entry debits Fixed assets with
/// it and pending input VAT with the tax, and credits Accounts payable with the total, for which
/// a payable open item is created. A cash purchase also pays that item in full from the money
/// account in the same entry, as a cash expense does. `annual_rate_bp` defaults to the
/// category's LISR art. 34 rate. Depreciation starts the month after `in_service_date` and is
/// posted by a disposal or a period close. `warnings` holds a `negative_balance` warning when a
/// cash purchase leaves the money account below zero.
#[utoipa::path(
    post,
    path = "/fixed-assets",
    tag = "fixed-assets",
    security(("bearer" = [])),
    params(IdempotencyHeader),
    request_body = AssetPurchaseRequest,
    responses(
        (status = 201, description = "The asset purchase was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The date is in a closed period (`period_closed`), or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the name, category, subtotal, tax, rate of depreciation, an in-service date before the date, the currency and rate, the payment, an unknown or inactive contact or money account, a date before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_fixed_asset(
    State(state): State<AppState>,
    Writer(user): Writer,
    Recording { key, request }: Recording<AssetPurchaseRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = asset_purchase(&state.store, actor, request).await;
    recorded(&state.store, result).await
}

/// Disposes of a fixed asset: a sale with `proceeds`, or a write-off without. Owners and
/// bookkeepers only.
///
/// First the depreciation still due is posted, one `depreciation` operation per month through
/// the last month end before `date`, each dated at its month end, which must be open. Then the
/// `asset_disposal` entry debits Accumulated depreciation with everything depreciated and the
/// money account with the proceeds' total, credits Fixed assets with the cost and collected
/// output VAT with the proceeds' tax, and books the proceeds' subtotal minus the book value as
/// Other income (a gain) or Other expenses (a loss). The asset becomes `disposed`; cancelling the
/// disposal makes it `active` again.
#[utoipa::path(
    post,
    path = "/fixed-assets/{id}/disposal",
    tag = "fixed-assets",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the fixed asset"), IdempotencyHeader),
    request_body = DisposalRequest,
    responses(
        (status = 201, description = "The disposal was recorded", body = DisposalResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such fixed asset (`not_found`)", body = ErrorBody),
        (status = 409, description = "The date, or a month of depreciation still due, is in a closed period (`period_closed`); the asset is already disposed or its purchase was cancelled (`asset_not_active`); or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "A field is invalid: the memo, a negative subtotal, the tax, an unknown or inactive money account or one not in the base currency, a date before the asset purchase, on or before the last month depreciated or before the opening balance, or a body that is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn dispose_fixed_asset(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiPath(id): ApiPath<Uuid>,
    Recording { key, request }: Recording<DisposalRequest>,
) -> Result<(StatusCode, Replayed, Json<DisposalResponse>), ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = dispose(&state.store, actor, id, request).await;
    let (disposal, replayed) = replay_disposal(&state.store, result).await?;
    Ok((
        StatusCode::CREATED,
        Replayed(replayed),
        Json(DisposalResponse {
            operation: disposal.detail.into(),
            depreciation_operation_ids: disposal.depreciation_ids,
            warnings: disposal.warnings,
        }),
    ))
}
