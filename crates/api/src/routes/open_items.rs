//! `/api/v1/open-items`: what customers owe the business and what it owes its suppliers.

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use gridflow_store::{OpenItem, OpenItemKind};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::AuthUser;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;

/// A receivable or payable.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenItemDto {
    pub id: Uuid,
    /// The operation that created it.
    pub operation_id: Uuid,
    /// `receivable` or `payable`.
    #[schema(value_type = String, example = "payable")]
    pub kind: OpenItemKind,
    pub contact_id: Option<Uuid>,
    #[schema(value_type = String, example = "MXN")]
    pub currency: String,
    /// The date of the operation that created it.
    pub document_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
    /// What was owed at the start, in minor units of `currency`.
    pub original: i64,
    /// What is still owed, in minor units of `currency`.
    pub outstanding: i64,
    /// The base-currency value `outstanding` is carried at.
    pub outstanding_base: i64,
    /// The VAT, in the base currency, still pending collection or payment.
    pub vat_pending_base: i64,
    /// `false` once its operation is cancelled.
    pub active: bool,
}

impl From<(OpenItem, NaiveDate)> for OpenItemDto {
    fn from((item, document_date): (OpenItem, NaiveDate)) -> Self {
        OpenItemDto {
            id: item.id,
            operation_id: item.operation_id,
            kind: item.kind,
            contact_id: item.contact_id,
            currency: item.currency.code().to_owned(),
            document_date,
            due_date: item.due_date,
            original: item.original,
            outstanding: item.outstanding,
            outstanding_base: item.outstanding_base,
            vat_pending_base: item.vat_pending_base,
            active: item.active,
        }
    }
}

/// A list of open items.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenItemsResponse {
    pub open_items: Vec<OpenItemDto>,
}

/// Which open items to list.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct OpenItemsQuery {
    /// `receivable` or `payable`. Required.
    #[param(value_type = String, example = "payable")]
    pub kind: OpenItemKind,
    /// `true` lists only active items with something outstanding. Defaults to `false`: every
    /// item of the kind.
    #[serde(default)]
    pub open: bool,
}

/// Lists receivables or payables by due date (those without one last), then id. Any signed-in
/// user can read them.
#[utoipa::path(
    get,
    path = "/open-items",
    tag = "open-items",
    security(("bearer" = [])),
    params(OpenItemsQuery),
    responses(
        (status = 200, description = "The open items", body = OpenItemsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "`kind` is missing or unknown, or a parameter is invalid or unknown (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_open_items(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(query): ApiQuery<OpenItemsQuery>,
) -> Result<Json<OpenItemsResponse>, ApiError> {
    let items = state.store.list_open_items(query.kind, query.open).await?;
    Ok(Json(OpenItemsResponse {
        open_items: items.into_iter().map(Into::into).collect(),
    }))
}
