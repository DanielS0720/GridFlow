//! `/api/v1/products`: what the business buys, makes and sells.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_core::{CategoryLevel, Quantity};
use gridflow_store::{NewProduct, Product, ProductKind, SerialItem, SerialStatus, StockRow};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::dto::nullable;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::validate;

/// A product as the API shows it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ProductDto {
    pub id: Uuid,
    /// The stock-keeping unit, or `null`.
    #[schema(example = "CAB-USB-1M")]
    pub sku: Option<String>,
    #[schema(example = "USB cable 1 m")]
    pub name: String,
    /// One of `resale`, `raw_material`, `finished_good` or `service`.
    #[schema(value_type = String, example = "resale")]
    pub kind: ProductKind,
    /// Whether each unit is tracked by its serial number.
    pub serial_tracked: bool,
    /// The unit of measure.
    #[schema(example = "pza")]
    pub unit: String,
    /// The `revenue` category its sales are filed under, or `null`.
    pub revenue_category_id: Option<Uuid>,
    /// Inactive products stay on past records but cannot be chosen for new ones.
    pub active: bool,
    /// The quantity in stock, as a decimal string with up to 3 decimals.
    #[schema(value_type = String, example = "0")]
    pub on_hand: Quantity,
    /// The cost of the stock, in minor units of the base currency.
    #[schema(example = 0)]
    pub stock_value_base: i64,
}

impl ProductDto {
    /// A product with its stock; `None` is a product that has never had any.
    fn new(product: Product, stock: Option<&StockRow>) -> Self {
        ProductDto {
            id: product.id,
            sku: product.sku,
            name: product.name,
            kind: product.kind,
            serial_tracked: product.serial_tracked,
            unit: product.unit,
            revenue_category_id: product.revenue_category_id,
            active: product.active,
            on_hand: stock.map_or(Quantity::ZERO, |stock| stock.on_hand),
            stock_value_base: stock.map_or(0, |stock| stock.value_base),
        }
    }
}

async fn stock_by_product(state: &AppState) -> Result<HashMap<Uuid, StockRow>, ApiError> {
    Ok(state
        .store
        .stock()
        .await?
        .into_iter()
        .map(|row| (row.product_id, row))
        .collect())
}

/// One unit of a serial-tracked product.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SerialDto {
    pub id: Uuid,
    /// The serial number, exactly as it was recorded.
    #[schema(example = "SN-0001")]
    pub serial: String,
    /// What the unit cost, in minor units of the base currency.
    #[schema(example = 1_500_000)]
    pub cost: i64,
    /// One of `in_stock`, `sold`, `returned`, `written_off` or `cancelled`. Only `in_stock`
    /// units count as stock.
    #[schema(value_type = String, example = "in_stock")]
    pub status: SerialStatus,
}

impl From<SerialItem> for SerialDto {
    fn from(item: SerialItem) -> Self {
        SerialDto {
            id: item.id,
            serial: item.serial,
            cost: item.cost,
            status: item.status,
        }
    }
}

/// The units of one product.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SerialsResponse {
    pub serials: Vec<SerialDto>,
}

/// Narrows the serials of a product.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct SerialsQuery {
    /// Only the units with this status: `in_stock`, `sold`, `returned`, `written_off` or
    /// `cancelled`. Leave it out for every unit.
    #[param(value_type = Option<String>, example = "in_stock")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<SerialStatus>,
}

/// Every product.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ProductsResponse {
    pub products: Vec<ProductDto>,
}

/// One product.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ProductResponse {
    pub product: ProductDto,
}

/// What it takes to add a product.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateProductRequest {
    /// The SKU, 1 to 64 characters after trimming. Unique, whatever the upper/lower case: `abc-1`
    /// and `ABC-1` are the same SKU. Leave it out or `null` for none.
    #[schema(example = "CAB-USB-1M")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    /// The name, 1 to 200 characters after trimming. Unique, whatever the upper/lower case:
    /// `USB cable` and `usb CABLE` are the same name. Accents count, so `cafe` and `café` differ.
    #[schema(example = "USB cable 1 m")]
    pub name: String,
    /// One of `resale`, `raw_material`, `finished_good` or `service`. It cannot be changed later.
    #[schema(value_type = String, example = "resale")]
    pub kind: ProductKind,
    /// Track each unit by serial number. Services cannot be tracked. It cannot be changed later.
    /// Defaults to `false`.
    #[serde(default)]
    pub serial_tracked: bool,
    /// The unit of measure, 1 to 16 characters after trimming. It cannot be changed later.
    #[schema(example = "pza")]
    pub unit: String,
    /// The category its sales are filed under: an active category of level `revenue`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revenue_category_id: Option<Uuid>,
}

/// What to change about a product. Fields left out stay as they are; the kind, serial tracking
/// and unit cannot change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateProductRequest {
    /// The new name, 1 to 200 characters after trimming. Unique, whatever the upper/lower case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The new SKU, 1 to 64 characters after trimming. Unique, whatever the upper/lower case.
    /// `null` removes it; leaving the field out keeps it.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub sku: Option<Option<String>>,
    /// The new revenue category: an active category of level `revenue`. `null` removes it;
    /// leaving the field out keeps it.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Uuid>)]
    pub revenue_category_id: Option<Option<Uuid>>,
    /// `false` deactivates the product, `true` reactivates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

async fn require_revenue_category(state: &AppState, id: Uuid) -> Result<(), ApiError> {
    let categories = state.store.list_categories().await?;
    let usable = categories.iter().any(|category| {
        category.id == id && category.active && category.level == CategoryLevel::Revenue
    });
    if usable {
        Ok(())
    } else {
        Err(ApiError::Validation(
            "revenue_category_id must be an active revenue category".into(),
        ))
    }
}

/// Lists every product, inactive ones included, oldest first.
///
/// `on_hand` and `stock_value_base` are the stock now: for a product that is not serial tracked,
/// what is left in its active purchase layers and what that cost; for a serial-tracked product,
/// its `in_stock` units and their cost. A product without stock shows `0`.
#[utoipa::path(
    get,
    path = "/products",
    tag = "products",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every product", body = ProductsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_products(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<ProductsResponse>, ApiError> {
    let products = state.store.list_products().await?;
    let stock = stock_by_product(&state).await?;
    Ok(Json(ProductsResponse {
        products: products
            .into_iter()
            .map(|product| {
                let row = stock.get(&product.id);
                ProductDto::new(product, row)
            })
            .collect(),
    }))
}

/// Lists the units of a serial-tracked product, by serial number.
///
/// Any signed-in user can read it. `status` narrows the list to one status. A product that is
/// not serial tracked has no units, so its list is empty.
#[utoipa::path(
    get,
    path = "/products/{id}/serials",
    tag = "products",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the product"), SerialsQuery),
    responses(
        (status = 200, description = "The units of the product", body = SerialsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "There is no such product (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, the status is unknown, or another query parameter was sent (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_serials(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<SerialsQuery>,
) -> Result<Json<SerialsResponse>, ApiError> {
    let items = state
        .store
        .serial_items_for_product(id, query.status)
        .await?;
    Ok(Json(SerialsResponse {
        serials: items.into_iter().map(SerialDto::from).collect(),
    }))
}

/// Adds an active product. Owners and bookkeepers only.
///
/// The SKU and the name must each be new, ignoring upper/lower case and the spaces around them.
#[utoipa::path(
    post,
    path = "/products",
    tag = "products",
    security(("bearer" = [])),
    request_body = CreateProductRequest,
    responses(
        (status = 201, description = "The product was created", body = ProductResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The SKU is taken (`sku_taken`) or the name is taken (`name_taken`), in either case, or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid, the kind is unknown, a service is serial tracked, the revenue category is not an active revenue category, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_product(
    State(state): State<AppState>,
    _writer: Writer,
    ApiJson(request): ApiJson<CreateProductRequest>,
) -> Result<(StatusCode, Json<ProductResponse>), ApiError> {
    let sku = request.sku.as_deref().map(validate::sku).transpose()?;
    let name = validate::name(&request.name)?;
    let unit = validate::unit(&request.unit)?;
    if request.kind == ProductKind::Service && request.serial_tracked {
        return Err(ApiError::Validation(
            "a service cannot be serial tracked".into(),
        ));
    }
    if let Some(id) = request.revenue_category_id {
        require_revenue_category(&state, id).await?;
    }
    let product = state
        .store
        .create_product(NewProduct {
            sku,
            name,
            kind: request.kind,
            serial_tracked: request.serial_tracked,
            unit,
            revenue_category_id: request.revenue_category_id,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(ProductResponse {
            product: ProductDto::new(product, None),
        }),
    ))
}

/// Renames a product, changes its SKU or revenue category and/or turns it on or off. Owners and
/// bookkeepers only.
///
/// A new SKU or name must be new as well, ignoring upper/lower case and the spaces around it; a
/// product may change the case of its own.
#[utoipa::path(
    patch,
    path = "/products/{id}",
    tag = "products",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the product to change")),
    request_body = UpdateProductRequest,
    responses(
        (status = 200, description = "The product after the change", body = ProductResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such product (`not_found`)", body = ErrorBody),
        (status = 409, description = "The SKU is taken (`sku_taken`) or the name is taken (`name_taken`), in either case, or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, a field is invalid or unknown, the revenue category is not an active revenue category, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_product(
    State(state): State<AppState>,
    _writer: Writer,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateProductRequest>,
) -> Result<Json<ProductResponse>, ApiError> {
    let name = request.name.as_deref().map(validate::name).transpose()?;
    let sku = match request.sku {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => Some(Some(validate::sku(&raw)?)),
    };
    if let Some(Some(category_id)) = request.revenue_category_id {
        require_revenue_category(&state, category_id).await?;
    }
    let product = state
        .store
        .update_product(id, name, sku, request.revenue_category_id, request.active)
        .await?;
    let stock = stock_by_product(&state).await?;
    let row = stock.get(&product.id);
    Ok(Json(ProductResponse {
        product: ProductDto::new(product, row),
    }))
}
