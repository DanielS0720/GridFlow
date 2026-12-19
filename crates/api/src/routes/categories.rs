//! `/api/v1/categories`: the income statement categories operations are filed under.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_core::CategoryLevel;
use gridflow_store::{Category, NewCategory};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::validate;

/// A category as the API shows it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CategoryDto {
    pub id: Uuid,
    #[schema(example = "Ventas")]
    pub name: String,
    /// The income statement level: `revenue`, `cost_of_sales`, `operating_expenses`,
    /// `other_income`, `other_expenses` or `income_tax`.
    #[schema(value_type = String, example = "revenue")]
    pub level: CategoryLevel,
    /// Inactive categories stay on past records but cannot be chosen for new ones.
    pub active: bool,
}

impl From<Category> for CategoryDto {
    fn from(category: Category) -> Self {
        CategoryDto {
            id: category.id,
            name: category.name,
            level: category.level,
            active: category.active,
        }
    }
}

/// Every category.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CategoriesResponse {
    pub categories: Vec<CategoryDto>,
}

/// One category.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CategoryResponse {
    pub category: CategoryDto,
}

/// What it takes to add a category.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCategoryRequest {
    /// The name, 1 to 200 characters after trimming. Unique within its level.
    #[schema(example = "Ventas")]
    pub name: String,
    /// The income statement level: `revenue`, `cost_of_sales`, `operating_expenses`,
    /// `other_income`, `other_expenses` or `income_tax`. It cannot be changed later.
    #[schema(value_type = String, example = "revenue")]
    pub level: CategoryLevel,
}

/// What to change about a category. Fields left out stay as they are; the level cannot change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCategoryRequest {
    /// The new name, 1 to 200 characters after trimming.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `false` deactivates the category, `true` reactivates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Lists every category, inactive ones included, oldest first.
#[utoipa::path(
    get,
    path = "/categories",
    tag = "categories",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every category", body = CategoriesResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_categories(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<CategoriesResponse>, ApiError> {
    let categories = state.store.list_categories().await?;
    Ok(Json(CategoriesResponse {
        categories: categories.into_iter().map(CategoryDto::from).collect(),
    }))
}

/// Adds an active category. Owners and bookkeepers only.
#[utoipa::path(
    post,
    path = "/categories",
    tag = "categories",
    security(("bearer" = [])),
    request_body = CreateCategoryRequest,
    responses(
        (status = 201, description = "The category was created", body = CategoryResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The level already has a category with that name (`name_taken`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid, the level is unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_category(
    State(state): State<AppState>,
    _writer: Writer,
    ApiJson(request): ApiJson<CreateCategoryRequest>,
) -> Result<(StatusCode, Json<CategoryResponse>), ApiError> {
    let name = validate::name(&request.name)?;
    let category = state
        .store
        .create_category(NewCategory {
            name,
            level: request.level,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(CategoryResponse {
            category: category.into(),
        }),
    ))
}

/// Renames a category and/or turns it on or off. Owners and bookkeepers only.
#[utoipa::path(
    patch,
    path = "/categories/{id}",
    tag = "categories",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the category to change")),
    request_body = UpdateCategoryRequest,
    responses(
        (status = 200, description = "The category after the change", body = CategoryResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such category (`not_found`)", body = ErrorBody),
        (status = 409, description = "The level already has a category with that name (`name_taken`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, a field is invalid or unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_category(
    State(state): State<AppState>,
    _writer: Writer,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateCategoryRequest>,
) -> Result<Json<CategoryResponse>, ApiError> {
    let name = request.name.as_deref().map(validate::name).transpose()?;
    let category = state
        .store
        .update_category(id, name, request.active)
        .await?;
    Ok(Json(CategoryResponse {
        category: category.into(),
    }))
}
