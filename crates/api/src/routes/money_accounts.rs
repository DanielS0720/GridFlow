//! `/api/v1/money-accounts`: the cash drawers, bank accounts and cards money sits in.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_core::Currency;
use gridflow_store::{MoneyAccount, MoneyAccountKind, NewMoneyAccount};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::validate;

/// A money account as the API shows it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MoneyAccountDto {
    pub id: Uuid,
    #[schema(example = "Caja chica")]
    pub name: String,
    /// One of `cash`, `bank`, `card` or `other`.
    #[schema(value_type = String, example = "cash")]
    pub kind: MoneyAccountKind,
    /// The ISO 4217 code of the account's currency.
    #[schema(value_type = String, example = "MXN")]
    #[serde(deserialize_with = "crate::dto::currency")]
    pub currency: Currency,
    /// Inactive accounts stay on past records but cannot be chosen for new ones.
    pub active: bool,
    /// What the account holds, in minor units of its own currency.
    #[schema(example = 0)]
    pub balance: i64,
    /// What the account holds, in minor units of the base currency.
    #[schema(example = 0)]
    pub balance_base: i64,
}

impl MoneyAccountDto {
    fn new(account: MoneyAccount, balance: i64, balance_base: i64) -> Self {
        MoneyAccountDto {
            id: account.id,
            name: account.name,
            kind: account.kind,
            currency: account.currency,
            active: account.active,
            balance,
            balance_base,
        }
    }
}

async fn balances(state: &AppState) -> Result<HashMap<Uuid, (i64, i64)>, ApiError> {
    Ok(state
        .store
        .money_account_balances()
        .await?
        .into_iter()
        .map(|(id, balance, balance_base)| (id, (balance, balance_base)))
        .collect())
}

/// Every money account.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MoneyAccountsResponse {
    pub money_accounts: Vec<MoneyAccountDto>,
}

/// One money account.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MoneyAccountResponse {
    pub money_account: MoneyAccountDto,
}

/// What it takes to add a money account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateMoneyAccountRequest {
    /// The name, 1 to 200 characters after trimming. Unique.
    #[schema(example = "Caja chica")]
    pub name: String,
    /// One of `cash`, `bank`, `card` or `other`. It cannot be changed later.
    #[schema(value_type = String, example = "cash")]
    pub kind: MoneyAccountKind,
    /// The ISO 4217 currency code, such as `MXN`. It cannot be changed later.
    #[schema(example = "MXN")]
    pub currency: String,
}

/// What to change about a money account. Fields left out stay as they are; the kind and the
/// currency cannot change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMoneyAccountRequest {
    /// The new name, 1 to 200 characters after trimming.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `false` deactivates the account, `true` reactivates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Lists every money account, inactive ones included, oldest first.
///
/// `balance` and `balance_base` are the sums of the account's money movements, `0` for an
/// account without any.
#[utoipa::path(
    get,
    path = "/money-accounts",
    tag = "money-accounts",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every money account", body = MoneyAccountsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_money_accounts(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<MoneyAccountsResponse>, ApiError> {
    let accounts = state.store.list_money_accounts().await?;
    let balances = balances(&state).await?;
    Ok(Json(MoneyAccountsResponse {
        money_accounts: accounts
            .into_iter()
            .map(|account| {
                let (balance, balance_base) =
                    balances.get(&account.id).copied().unwrap_or_default();
                MoneyAccountDto::new(account, balance, balance_base)
            })
            .collect(),
    }))
}

/// Adds an active money account. Owners and bookkeepers only.
#[utoipa::path(
    post,
    path = "/money-accounts",
    tag = "money-accounts",
    security(("bearer" = [])),
    request_body = CreateMoneyAccountRequest,
    responses(
        (status = 201, description = "The money account was created", body = MoneyAccountResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The name is taken (`name_taken`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid, the currency or kind is unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_money_account(
    State(state): State<AppState>,
    _writer: Writer,
    ApiJson(request): ApiJson<CreateMoneyAccountRequest>,
) -> Result<(StatusCode, Json<MoneyAccountResponse>), ApiError> {
    let name = validate::name(&request.name)?;
    let currency = Currency::parse(request.currency.trim()).map_err(|_| {
        ApiError::Validation("currency is not a supported ISO 4217 currency code".into())
    })?;
    let account = state
        .store
        .create_money_account(NewMoneyAccount {
            name,
            kind: request.kind,
            currency,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(MoneyAccountResponse {
            money_account: MoneyAccountDto::new(account, 0, 0),
        }),
    ))
}

/// Renames a money account and/or turns it on or off. Owners and bookkeepers only.
#[utoipa::path(
    patch,
    path = "/money-accounts/{id}",
    tag = "money-accounts",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the money account to change")),
    request_body = UpdateMoneyAccountRequest,
    responses(
        (status = 200, description = "The money account after the change", body = MoneyAccountResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such money account (`not_found`)", body = ErrorBody),
        (status = 409, description = "The name is taken (`name_taken`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, a field is invalid or unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_money_account(
    State(state): State<AppState>,
    _writer: Writer,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateMoneyAccountRequest>,
) -> Result<Json<MoneyAccountResponse>, ApiError> {
    let name = request.name.as_deref().map(validate::name).transpose()?;
    let account = state
        .store
        .update_money_account(id, name, request.active)
        .await?;
    let (balance, balance_base) = balances(&state)
        .await?
        .get(&account.id)
        .copied()
        .unwrap_or_default();
    Ok(Json(MoneyAccountResponse {
        money_account: MoneyAccountDto::new(account, balance, balance_base),
    }))
}
