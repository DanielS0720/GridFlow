//! `/api/v1/recipes` and `/api/v1/products/{id}/recipe`: what a finished good is made of.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use gridflow_core::{Quantity, convert_quantity};
use gridflow_store::{NewRecipe, Product, Recipe, RecipeLine};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::ops::document::invalid;
use crate::ops::recipe::{InputLine, check_input_count, check_inputs, check_output};
use crate::validate;

/// The recipe of a finished good, replacing the whole of any it has.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PutRecipeRequest {
    /// How many units of the product, in its own unit, the inputs make: a positive decimal string
    /// with up to 3 decimals, whole for a product counted in pieces.
    #[schema(value_type = String, example = "2")]
    pub yield_quantity: Quantity,
    /// Up to 500 characters. Left out or `null` means none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// 1 to 100 inputs.
    pub lines: Vec<RecipeLineRequest>,
}

/// One input of a recipe.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecipeLineRequest {
    /// An active raw material or finished good that is not serial tracked, other than the product
    /// the recipe makes. Each one appears once.
    pub product_id: Uuid,
    /// How much the whole recipe takes, in `unit`: a positive decimal string with up to 3
    /// decimals.
    #[schema(value_type = String, example = "500")]
    pub quantity: Quantity,
    /// The unit of `quantity`, 1 to 16 characters. It must convert exactly into the input's own
    /// unit (`kg` and `g`, `L` and `mL`, or the same unit). Leave it out or `null` for the input's
    /// own unit.
    #[schema(example = "g")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// A recipe as the API shows it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecipeDto {
    /// The finished good the recipe makes.
    pub product_id: Uuid,
    /// The name of that product.
    #[schema(example = "Vanilla cake")]
    pub name: String,
    /// The unit of that product, the one `yield_quantity` is in.
    #[schema(example = "pza")]
    pub unit: String,
    /// How many units the inputs make.
    #[schema(value_type = String, example = "2")]
    pub yield_quantity: Quantity,
    /// Empty when there are none.
    pub notes: String,
    /// The inputs, in the order they were given.
    pub lines: Vec<RecipeLineDto>,
    pub updated_at: DateTime<Utc>,
    /// The id of the user who saved it.
    pub updated_by: Uuid,
}

/// One input of a recipe as the API shows it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecipeLineDto {
    /// The 0-based position of the line.
    pub line_no: i32,
    pub product_id: Uuid,
    /// The name of the input.
    #[schema(example = "Flour")]
    pub name: String,
    /// How much the whole recipe takes, in `unit`.
    #[schema(value_type = String, example = "500")]
    pub quantity: Quantity,
    /// The unit the recipe is written in; a known unit shows its symbol: `kg`, `g`, `L`, `mL` or
    /// `pza`.
    #[schema(example = "g")]
    pub unit: String,
    /// The same quantity in `stock_unit`.
    #[schema(value_type = String, example = "0.5")]
    pub stock_quantity: Quantity,
    /// The input's own unit, the one its stock is kept in, as the product states it.
    #[schema(example = "kg")]
    pub stock_unit: String,
}

/// One recipe.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct RecipeResponse {
    pub recipe: RecipeDto,
}

/// Every recipe.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct RecipesResponse {
    pub recipes: Vec<RecipeDto>,
}

impl RecipeDto {
    /// `products` must be read after the recipe: products are never deleted, so it then holds
    /// every one the recipe names.
    fn new(recipe: Recipe, products: &HashMap<Uuid, Product>) -> Result<Self, ApiError> {
        let output = product_of(products, recipe.product_id)?;
        let lines = recipe
            .lines
            .into_iter()
            .map(|line| {
                let input = product_of(products, line.input_product_id)?;
                let stock_quantity = convert_quantity(line.quantity, &line.unit, &input.unit)
                    .map_err(|error| {
                        ApiError::Backend(format!("a stored recipe does not convert: {error}"))
                    })?;
                Ok(RecipeLineDto {
                    line_no: line.line_no,
                    product_id: input.id,
                    name: input.name.clone(),
                    quantity: line.quantity,
                    unit: line.unit,
                    stock_quantity,
                    stock_unit: input.unit.clone(),
                })
            })
            .collect::<Result<_, ApiError>>()?;
        Ok(RecipeDto {
            product_id: output.id,
            name: output.name.clone(),
            unit: output.unit.clone(),
            yield_quantity: recipe.yield_qty,
            notes: recipe.notes,
            lines,
            updated_at: recipe.updated_at,
            updated_by: recipe.updated_by,
        })
    }
}

fn product_of(products: &HashMap<Uuid, Product>, id: Uuid) -> Result<&Product, ApiError> {
    products
        .get(&id)
        .ok_or_else(|| ApiError::Backend("a product of a recipe was not read".into()))
}

async fn products_by_id(state: &AppState) -> Result<HashMap<Uuid, Product>, ApiError> {
    Ok(state
        .store
        .list_products()
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect())
}

/// Lists every recipe, by the name of its product.
#[utoipa::path(
    get,
    path = "/recipes",
    tag = "recipes",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every recipe", body = RecipesResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_recipes(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<RecipesResponse>, ApiError> {
    let recipes = state.store.list_recipes().await?;
    let products = products_by_id(&state).await?;
    Ok(Json(RecipesResponse {
        recipes: recipes
            .into_iter()
            .map(|recipe| RecipeDto::new(recipe, &products))
            .collect::<Result<_, _>>()?,
    }))
}

/// Reads the recipe of a product.
#[utoipa::path(
    get,
    path = "/products/{id}/recipe",
    tag = "recipes",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the product the recipe makes")),
    responses(
        (status = 200, description = "The recipe", body = RecipeResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "The product has no recipe or does not exist (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn get_recipe(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<RecipeResponse>, ApiError> {
    let recipe = state.store.recipe(id).await?;
    let products = products_by_id(&state).await?;
    Ok(Json(RecipeResponse {
        recipe: RecipeDto::new(recipe, &products)?,
    }))
}

/// Saves the recipe of a finished good, replacing the whole of any it has. Owners and bookkeepers
/// only.
///
/// A quantity whose unit does not convert exactly into the input's own, such as 2.5 g of a
/// product kept in kg, is refused, never rounded.
#[utoipa::path(
    put,
    path = "/products/{id}/recipe",
    tag = "recipes",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the product the recipe makes")),
    request_body = PutRecipeRequest,
    responses(
        (status = 200, description = "The recipe as it was saved", body = RecipeResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The product does not exist or is not an active finished good without serial numbers, a field is invalid, or the body is not the expected JSON (`validation_error`). An input that is unknown, inactive, a service, resale goods, serial tracked, repeated or the product itself, a quantity of zero, and a unit that is blank or does not convert exactly name their line in `details.line`", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn put_recipe(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<PutRecipeRequest>,
) -> Result<Json<RecipeResponse>, ApiError> {
    let notes = validate::notes(request.notes.as_deref())?;
    check_input_count("recipe", request.lines.len())?;
    let products = products_by_id(&state).await?;
    let Some(output) = products.get(&id) else {
        return invalid("the product does not exist");
    };
    check_output(output, "yield_quantity", request.yield_quantity)?;
    let inputs: Vec<InputLine<'_>> = request
        .lines
        .iter()
        .map(|line| InputLine {
            product_id: line.product_id,
            quantity: line.quantity,
            unit: line.unit.as_deref(),
        })
        .collect();
    let lines = (0_i32..)
        .zip(check_inputs(id, &inputs, &products)?)
        .map(|(line_no, input)| RecipeLine {
            line_no,
            input_product_id: input.product_id,
            quantity: input.quantity,
            unit: input.unit,
        })
        .collect();
    let recipe = state
        .store
        .put_recipe(NewRecipe {
            product_id: id,
            yield_qty: request.yield_quantity,
            notes,
            lines,
            updated_by: user.user.id,
        })
        .await?;
    Ok(Json(RecipeResponse {
        recipe: RecipeDto::new(recipe, &products)?,
    }))
}

/// Deletes the recipe of a product; the product stays. Owners and bookkeepers only.
#[utoipa::path(
    delete,
    path = "/products/{id}/recipe",
    tag = "recipes",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the product the recipe makes")),
    responses(
        (status = 204, description = "The recipe was deleted"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "The product has no recipe or does not exist (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn delete_recipe(
    State(state): State<AppState>,
    _writer: Writer,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.store.delete_recipe(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
