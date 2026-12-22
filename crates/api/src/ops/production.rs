//! Production orders: raw materials turned into finished goods (spec §7.6).
//!
//! An order has no contact, currency, tax or open item: it is in the base currency and its entry
//! only moves value within Inventory, from what it used to what it made. The income statement
//! sees the cost when the finished goods are sold or written off.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, CoreError, EntryBuilder, Quantity, SystemAccount, TaxTreatment, scale_quantity,
};
use gridflow_store::{
    Operation, OperationDetail, OperationKind, OperationLine, Product, ProductionRole, Recipe,
    SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::invalid;
use crate::ops::recipe::{InputLine, check_input_count, check_inputs, check_output};
use crate::ops::stock::{StockOut, Units, add_stock};
use crate::ops::{Actor, PostingContext, checked_sum, referenced};
use crate::validate;

/// How many times an order made from the recipe starts over because the recipe got new inputs
/// before its products were locked.
const RECIPE_ATTEMPTS: usize = 5;

/// The message of the `422` for an order whose inputs are all worth nothing: such an order would
/// make goods without a cost. The desktop app recognises the refusal by this text.
pub const NO_COST_MESSAGE: &str = "the inputs have no cost to carry";

/// "I made `quantity` units of `product_id`".
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductionRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// What was made: an active finished good that is not serial tracked.
    pub product_id: Uuid,
    /// How many units came out, in the product's own unit: a positive decimal string with up to 3
    /// decimals, whole for a product counted in pieces.
    #[schema(value_type = String, example = "10")]
    pub quantity: Quantity,
    /// 1 to 100 inputs: what was really used, normal waste included. Left out, the order uses the
    /// product's recipe scaled to `quantity`, rounded to thousandths of each input's own unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<ProductionInput>>,
}

/// One input an order used.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductionInput {
    /// An active raw material or finished good that is not serial tracked, other than the product
    /// the order makes. Each one appears once.
    pub product_id: Uuid,
    /// How much the whole order used, in `unit`: a positive decimal string with up to 3 decimals.
    #[schema(value_type = String, example = "2.5")]
    pub quantity: Quantity,
    /// The unit of `quantity`, 1 to 16 characters. It must convert exactly into the input's own
    /// unit, which is the default.
    #[schema(example = "kg")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// What an order takes of one product, in the product's own unit.
struct Use {
    product_id: Uuid,
    quantity: Quantity,
}

/// Records a production order: validate → begin → lock the output and the inputs, read the
/// recipe if the request has no inputs → read layers → compute → record → layers, consumptions
/// and the new layer → commit.
///
/// Each input costs what it takes, FIFO as in a sale, and the output gets one layer worth exactly
/// the sum, so normal waste stays in the cost of the goods (owner decisions D6-A and D9-A) and
/// the value of the inventory does not change. An order whose inputs are all worth zero is a
/// `422`: there is nothing to post.
pub async fn produce(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: ProductionRequest,
) -> Result<OperationDetail, ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;
    if let Some(inputs) = &request.inputs {
        check_input_count("production order", inputs.len())?;
    }
    for _ in 0..RECIPE_ATTEMPTS {
        let mut ctx = PostingContext::begin(store, actor.clone()).await?;
        ctx.check_date(request.date)?;
        if let Some((products, uses)) = lock_and_plan(&mut ctx, &request).await? {
            return post(ctx, &request, memo, &products, &uses).await;
        }
    }
    invalid("the recipe changed while the order was being recorded; try again")
}

/// Locks the output and every input in one call and returns them with what the order uses.
///
/// Without inputs in the request they come from the recipe, which can only change until the
/// output is locked: it is read once to know what to lock and again under the lock, and only
/// the second reading counts. `None` if that one names a product that was not locked. Locking it
/// now would break the ascending order that prevents deadlocks, so the caller starts over in a
/// new transaction.
async fn lock_and_plan(
    ctx: &mut PostingContext,
    request: &ProductionRequest,
) -> Result<Option<(HashMap<Uuid, Product>, Vec<Use>)>, ApiError> {
    let mut ids = vec![request.product_id];
    match &request.inputs {
        Some(inputs) => ids.extend(inputs.iter().map(|input| input.product_id)),
        None => {
            if let Some(recipe) = ctx.tx.recipe(request.product_id).await? {
                ids.extend(recipe.lines.iter().map(|line| line.input_product_id));
            }
        }
    }
    let products: HashMap<Uuid, Product> =
        referenced(ctx.tx.lock_products(&ids).await, "product_id")?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
    check_output(&products[&request.product_id], "quantity", request.quantity)?;

    let uses = match &request.inputs {
        Some(inputs) => stated_uses(request.product_id, inputs, &products)?,
        None => {
            let Some(recipe) = ctx.tx.recipe(request.product_id).await? else {
                return invalid("this product has no recipe; send the inputs");
            };
            if recipe
                .lines
                .iter()
                .any(|line| !products.contains_key(&line.input_product_id))
            {
                return Ok(None);
            }
            recipe_uses(&recipe, request.quantity, &products)?
        }
    };
    Ok(Some((products, uses)))
}

fn stated_uses(
    output_id: Uuid,
    inputs: &[ProductionInput],
    products: &HashMap<Uuid, Product>,
) -> Result<Vec<Use>, ApiError> {
    let lines: Vec<InputLine<'_>> = inputs
        .iter()
        .map(|input| InputLine {
            product_id: input.product_id,
            quantity: input.quantity,
            unit: input.unit.as_deref(),
        })
        .collect();
    Ok(check_inputs(output_id, &lines, products)?
        .into_iter()
        .map(|input| Use {
            product_id: input.product_id,
            quantity: input.stock_quantity,
        })
        .collect())
}

/// The recipe scaled to `quantity`. Each line is converted into the input's own unit and only
/// then scaled: 500 g for 3 cakes of a product kept in kg is 0.5 kg, and 0.167 kg for one cake,
/// while 166.667 g would not convert exactly.
fn recipe_uses(
    recipe: &Recipe,
    quantity: Quantity,
    products: &HashMap<Uuid, Product>,
) -> Result<Vec<Use>, ApiError> {
    let lines: Vec<InputLine<'_>> = recipe
        .lines
        .iter()
        .map(|line| InputLine {
            product_id: line.input_product_id,
            quantity: line.quantity,
            unit: Some(&line.unit),
        })
        .collect();
    check_inputs(recipe.product_id, &lines, products)?
        .into_iter()
        .enumerate()
        .map(|(index, input)| {
            let scaled = match scale_quantity(input.stock_quantity, recipe.yield_qty, quantity) {
                Err(CoreError::InvalidQuantity) => {
                    invalid("the recipe needs less than 0.001 of this input; send the inputs")
                }
                other => other.map_err(ApiError::from),
            };
            Ok(Use {
                product_id: input.product_id,
                quantity: scaled.map_err(|error| error.at_line(index))?,
            })
        })
        .collect()
}

async fn post(
    mut ctx: PostingContext,
    request: &ProductionRequest,
    memo: String,
    products: &HashMap<Uuid, Product>,
    uses: &[Use],
) -> Result<OperationDetail, ApiError> {
    let units = Units::new();
    let wanted: Vec<Uuid> = uses.iter().map(|used| used.product_id).collect();
    let mut out = StockOut::read(&mut ctx, products, wanted, &units, request.date).await?;
    let mut op = ctx.new_operation(
        OperationKind::Production,
        request.date,
        None,
        ctx.base(),
        None,
        memo.clone(),
    );

    let mut input_lines = Vec::with_capacity(uses.len());
    for (index, used) in uses.iter().enumerate() {
        let product = &products[&used.product_id];
        let line_no = i32::try_from(index + 1).expect("at most 100 inputs");
        let cost = out
            .take(&units, op.id, line_no, product, used.quantity, &[])
            .map_err(|error| error.at_line(index))?;
        input_lines.push(order_line(
            &op,
            line_no,
            product,
            used.quantity,
            cost,
            ProductionRole::Input,
        ));
    }
    let total = checked_sum(input_lines.iter().map(|line| line.cost_base))?;
    if total == 0 {
        return invalid(NO_COST_MESSAGE);
    }

    let inventory = || AccountRef::System(SystemAccount::Inventory);
    let mut entry = EntryBuilder::new(request.date, memo);
    entry.add(inventory(), None, total);
    for line in &input_lines {
        entry.add(inventory(), None, -line.cost_base);
    }
    let output = &products[&request.product_id];
    let mut lines = vec![order_line(
        &op,
        0,
        output,
        request.quantity,
        total,
        ProductionRole::Output,
    )];
    lines.append(&mut input_lines);

    ctx.record(&mut op, &lines, entry).await?;
    // `WrittenOff` is only what `write` would give serial units it took, and none is ever taken:
    // serial-tracked products are refused as inputs and outputs (D10-A).
    out.write(&mut ctx, SerialStatus::WrittenOff).await?;
    add_stock(&mut ctx, &op, 0, output.id, request.quantity, total, &[]).await?;
    ctx.commit(op.id).await
}

fn order_line(
    op: &Operation,
    line_no: i32,
    product: &Product,
    quantity: Quantity,
    cost_base: i64,
    role: ProductionRole,
) -> OperationLine {
    OperationLine {
        operation_id: op.id,
        line_no,
        product_id: Some(product.id),
        category_id: None,
        fixed_asset_id: None,
        description: product.name.clone(),
        quantity: Some(quantity),
        unit_price: None,
        subtotal: 0,
        treatment: TaxTreatment::Exempt,
        tax: 0,
        total: 0,
        subtotal_base: 0,
        tax_base: 0,
        cost_base,
        source: None,
        adjustment_kind: None,
        production_role: Some(role),
    }
}
