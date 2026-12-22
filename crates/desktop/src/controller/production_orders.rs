//! The production orders of the production screen: "I made 10 cakes, and this is what I really
//! used" (spec §7.6). The recipe fills the inputs in, the user corrects them, and the order is
//! always sent with them, so normal waste stays in its cost (owner decision D6-A).
//!
//! The products and the recipes are the ones `controller::production` loads: both tabs of the
//! screen see the same ones.

use std::collections::{HashMap, HashSet};

use gridflow_api::ops::production::{NO_COST_MESSAGE, ProductionInput, ProductionRequest};
use gridflow_api::ops::recipe::MAX_INPUTS;
use gridflow_api::reports::format::money;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::routes::operations::{OperationDetailDto, OperationDto};
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_api::routes::recipes::{RecipeDto, RecipeLineDto};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{
    CoreError, Currency, Quantity, Unit, convert_quantity, normalize_unit, scale_quantity,
};
use gridflow_store::{OperationKind, ProductionRole};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem};
use tokio::task::JoinSet;
use uuid::Uuid;

use super::assets::recent_operations;
use super::catalogs::{copy, format_quantity};
use super::documents::{
    PostError, RECENT_LIMIT, date_field, id_at, index_of, left_behind, list_key, memo_field, model,
    on_form_line, parse_quantity, refusal_in, today,
};
use super::operations::{CorrectionDraft, CorrectionForm};
use super::production::{
    active_product, check_unit, choice_name, keep_amount, recipe_inputs, recipe_outputs, unit_at,
    unit_choice,
};
use super::startup::FormErrors;
use super::{Controller, Inner, Screen, UiError, resolve_error};
use crate::{AppWindow, Messages, OrderErrors, OrderLine, Orders};

/// How many orders are asked for at the same time.
const PARALLEL_DETAILS: usize = 4;

/// An input of the order form, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductionInputForm {
    pub product_id: Option<Uuid>,
    /// What was really used.
    pub quantity: String,
    /// The unit `quantity` is in; blank is the input's own.
    pub unit: String,
    /// The unit the user picked for this input, which the plan is filled in when that is exact;
    /// blank for the recipe's.
    pub chosen_unit: String,
    /// The recipe scaled to the order, in `planned_unit`; `None` when the recipe does not have
    /// this input or the order has no quantity yet.
    pub planned: Option<Quantity>,
    /// Kept apart from `unit`, which the user can change to one the plan does not convert to.
    pub planned_unit: String,
    /// The user wrote something other than the plan: a new quantity of the order leaves it alone.
    pub edited: bool,
}

impl ProductionInputForm {
    /// An input the recipe asks for, not scaled yet.
    fn of_recipe(line: &RecipeLineDto) -> ProductionInputForm {
        ProductionInputForm {
            product_id: Some(line.product_id),
            unit: line.unit.clone(),
            ..ProductionInputForm::default()
        }
    }

    /// Neither a product nor a quantity: the line is left out of the order.
    fn is_blank(&self) -> bool {
        self.product_id.is_none() && self.quantity.trim().is_empty()
    }

    /// Writes the plan on the line, in the unit the user picked if that is exact, or nothing
    /// when there is no plan.
    fn fill(&mut self) {
        let Some(planned) = self.planned else {
            self.quantity = String::new();
            return;
        };
        let chosen = Some(self.chosen_unit.as_str())
            .filter(|unit| !unit.is_empty())
            .and_then(|unit| {
                let quantity = convert_quantity(planned, &self.planned_unit, unit).ok()?;
                Some((quantity, unit))
            });
        let (quantity, unit) = chosen.unwrap_or((planned, &self.planned_unit));
        self.quantity = quantity.to_string();
        self.unit = unit.to_owned();
    }

    /// How far what was used is from the plan, such as `+0.1 kg`; `None` when it is the same or
    /// either is missing.
    fn variance(&self) -> Option<String> {
        let planned = self.planned?;
        let actual = parse_quantity(&self.quantity).ok()?;
        let unit = match self.unit.trim() {
            "" => self.planned_unit.as_str(),
            unit => unit,
        };
        // Of the two units, converting into the smaller one is always exact.
        let (difference, unit) = match convert_quantity(planned, &self.planned_unit, unit) {
            Ok(planned) => (actual.checked_sub(planned).ok()?, unit),
            Err(_) => {
                let actual = convert_quantity(actual, unit, &self.planned_unit).ok()?;
                (
                    actual.checked_sub(planned).ok()?,
                    self.planned_unit.as_str(),
                )
            }
        };
        if difference == Quantity::ZERO {
            return None;
        }
        let sign = if difference.is_positive() { "+" } else { "" };
        Some(format!("{sign}{} {unit}", format_quantity(difference)))
    }
}

/// A production order, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductionForm {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The finished good that was made.
    pub product_id: Option<Uuid>,
    /// How many units came out, in the product's own unit.
    pub quantity: String,
    pub memo: String,
    pub inputs: Vec<ProductionInputForm>,
    /// It corrects a recorded order (§7.7): its inputs are what was really used, so none of them,
    /// picked or added ones included, ever takes a quantity from the recipe.
    pub corrected: bool,
}

/// The line of `recipe` that takes `product_id`.
fn recipe_line(recipe: Option<&RecipeDto>, product_id: Option<Uuid>) -> Option<&RecipeLineDto> {
    recipe?
        .lines
        .iter()
        .find(|line| Some(line.product_id) == product_id)
}

/// What `made` units take of `line`, of a recipe that makes `yields`, with its unit. It is scaled
/// in the unit the input's stock is kept in, as the API does, then written in the recipe's unit
/// when that is exact: the order posts what the API would work out by itself.
fn planned(
    line: &RecipeLineDto,
    yields: Quantity,
    made: Quantity,
) -> Result<(Quantity, String), &'static str> {
    let stock = scale_quantity(line.stock_quantity, yields, made).map_err(|error| match error {
        CoreError::InvalidQuantity => "too_little",
        _ => "too_large",
    })?;
    Ok(
        match convert_quantity(stock, &line.stock_unit, &line.unit) {
            Ok(quantity) => (quantity, line.unit.clone()),
            Err(_) => (stock, normalize_unit(&line.stock_unit)),
        },
    )
}

/// Whether `quantity` cannot be made of a product kept in `unit`: part of a piece.
fn part_of_a_piece(quantity: Quantity, unit: &str) -> bool {
    Unit::parse(unit) == Some(Unit::Piece) && !quantity.is_whole()
}

impl ProductionForm {
    /// The order of `quantity` units of what `recipe` makes, with its inputs scaled, or the
    /// fields to fix: `quantity`, or `inputs[i].quantity` for an input that scales down to
    /// nothing.
    pub fn from_recipe(
        recipe: &RecipeDto,
        quantity: &str,
        date: &str,
    ) -> Result<ProductionForm, FormErrors> {
        let mut errors = FormErrors::default();
        match parse_quantity(quantity) {
            Ok(made) if part_of_a_piece(made, &recipe.unit) => {
                errors.add("quantity", "whole_pieces");
            }
            Ok(_) => {}
            Err(code) => errors.add("quantity", code),
        }
        let mut form = ProductionForm {
            date: date.to_owned(),
            product_id: Some(recipe.product_id),
            quantity: quantity.to_owned(),
            memo: String::new(),
            inputs: recipe
                .lines
                .iter()
                .map(ProductionInputForm::of_recipe)
                .collect(),
            corrected: false,
        };
        errors.merge(form.scale(Some(recipe)));
        if errors.is_empty() {
            Ok(form)
        } else {
            Err(errors)
        }
    }

    /// The form that records `order` again, dated as it was, each quantity in its product's own
    /// unit (`products` has the ones of its lines). `None` when `order` is not a production order.
    pub fn from_detail(
        order: &OperationDetailDto,
        products: &[ProductDto],
    ) -> Option<ProductionForm> {
        let made = Made::of(order)?;
        let inputs = order
            .lines
            .iter()
            .filter(|line| line.production_role == Some(ProductionRole::Input))
            .map(|line| ProductionInputForm {
                product_id: line.product_id,
                quantity: line.quantity.map(|q| q.to_string()).unwrap_or_default(),
                unit: find_product(products, line.product_id)
                    .map(|product| normalize_unit(&product.unit))
                    .unwrap_or_default(),
                edited: true,
                ..ProductionInputForm::default()
            })
            .collect();
        Some(ProductionForm {
            date: order.header.date.to_string(),
            product_id: made.product_id,
            quantity: made.quantity.to_string(),
            memo: order.header.memo.clone(),
            inputs,
            corrected: true,
        })
    }

    /// Nothing is typed on it yet, whatever its date.
    fn is_blank(&self) -> bool {
        self.product_id.is_none()
            && self.quantity.trim().is_empty()
            && self.memo.trim().is_empty()
            && self.inputs.iter().all(ProductionInputForm::is_blank)
    }

    /// Works out what `recipe` plans for each input, without changing what is typed. The errors
    /// are of the inputs it cannot plan.
    fn plan(&mut self, recipe: Option<&RecipeDto>) -> FormErrors {
        let mut errors = FormErrors::default();
        let made = parse_quantity(&self.quantity).ok();
        for (index, input) in self.inputs.iter_mut().enumerate() {
            input.planned = None;
            input.planned_unit = String::new();
            let (Some(recipe), Some(line), Some(made)) =
                (recipe, recipe_line(recipe, input.product_id), made)
            else {
                continue;
            };
            match planned(line, recipe.yield_quantity, made) {
                Ok((quantity, unit)) => {
                    input.planned = Some(quantity);
                    input.planned_unit = unit;
                }
                Err(code) if !input.edited => {
                    errors.add(list_key("inputs", index, "quantity"), code);
                }
                Err(_) => {}
            }
        }
        errors
    }

    /// The order's quantity changed: the inputs of `recipe` take what it plans now (nothing
    /// while the quantity is not a number), except the ones the user edited. The errors are of
    /// the inputs that scale down to nothing. A corrected order only shows the new plan.
    pub fn scale(&mut self, recipe: Option<&RecipeDto>) -> FormErrors {
        let errors = self.plan(recipe);
        if self.corrected {
            return FormErrors::default();
        }
        for input in &mut self.inputs {
            if !input.edited && recipe_line(recipe, input.product_id).is_some() {
                input.fill();
            }
        }
        errors
    }

    /// The user changed the quantity or the unit of input `index`, of an order made with
    /// `recipe`: the line keeps them from now on, unless they are the planned ones again or the
    /// recipe is still to fill the line in.
    pub fn typed(&mut self, index: usize, recipe: Option<&RecipeDto>) {
        self.plan(recipe);
        let input = &mut self.inputs[index];
        let to_fill =
            input.quantity.trim().is_empty() && recipe_line(recipe, input.product_id).is_some();
        input.edited = match input.planned {
            Some(_) => parse_quantity(&input.quantity).is_err() || input.variance().is_some(),
            None => !to_fill,
        };
    }

    /// The user picked `product` for input `index`, of an order made with `recipe`. An input of
    /// the recipe takes what it plans; for any other one, and in a corrected order, the line keeps
    /// its quantity only in the unit it was written in. Picking the same product again changes
    /// nothing.
    pub fn pick(&mut self, index: usize, product: Option<&ProductDto>, recipe: Option<&RecipeDto>) {
        let input = &mut self.inputs[index];
        let id = product.map(|product| product.id);
        if input.product_id == id {
            return;
        }
        // Without a product before, the quantity has no unit yet: the user typed it first.
        let typed_first = input.product_id.is_none() && !input.quantity.trim().is_empty();
        input.product_id = id;
        input.chosen_unit = String::new();
        match recipe_line(recipe, id).filter(|_| !self.corrected) {
            Some(line) if typed_first => {
                input.unit.clone_from(&line.unit);
                self.typed(index, recipe);
            }
            Some(line) => {
                input.unit.clone_from(&line.unit);
                input.edited = false;
                self.plan(recipe);
                self.inputs[index].fill();
            }
            None => {
                keep_amount(product, &mut input.quantity, &mut input.unit);
                input.edited = true;
                self.plan(recipe);
            }
        }
    }

    /// The recipe of the product went from `old` to `new`: inputs it no longer has leave the
    /// form, with the empty lines, and its new ones join it. What the user edited or removed
    /// stays that way, and so does a corrected order.
    pub fn follow(&mut self, old: Option<&RecipeDto>, new: Option<&RecipeDto>) {
        if self.corrected {
            return;
        }
        self.inputs
            .retain(|input| input.edited || recipe_line(new, input.product_id).is_some());
        for line in new.iter().flat_map(|recipe| &recipe.lines) {
            let id = Some(line.product_id);
            if recipe_line(old, id).is_none()
                && self.inputs.iter().all(|input| input.product_id != id)
            {
                self.inputs.push(ProductionInputForm::of_recipe(line));
            }
        }
    }

    /// Another product was picked, whose recipe is `new`: its inputs take the place of the ones
    /// on the form. Without a recipe, the inputs the user added to the `old` one stay. A corrected
    /// order keeps the inputs it has.
    pub fn choose(&mut self, old: Option<&RecipeDto>, new: Option<&RecipeDto>) {
        if self.corrected {
            return;
        }
        self.inputs.retain(|input| {
            new.is_none() && input.edited && recipe_line(old, input.product_id).is_none()
        });
        self.follow(None, new);
    }

    /// For each input, how far what was used is from the recipe, such as `+0.1 kg`; `None` when
    /// it is the same or the recipe does not say.
    pub fn variance(&self) -> Vec<Option<String>> {
        self.inputs
            .iter()
            .map(ProductionInputForm::variance)
            .collect()
    }

    /// The inputs that are sent, each with its index in the form.
    fn sent(&self) -> impl Iterator<Item = (usize, &ProductionInputForm)> {
        self.inputs
            .iter()
            .enumerate()
            .filter(|(_, input)| !input.is_blank())
    }

    /// The request that records the order, always with its inputs, or the fields to fix: `date`,
    /// `product`, `quantity`, `memo`, `inputs`, `inputs[i].product` and `inputs[i].quantity`,
    /// where `i` counts the blank lines too.
    pub fn to_request(&self) -> Result<ProductionRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        if self.product_id.is_none() {
            errors.add("product", "required");
        }
        let quantity = parse_quantity(&self.quantity)
            .map_err(|code| errors.add("quantity", code))
            .ok();
        let memo = memo_field(&mut errors, &self.memo);
        match self.sent().count() {
            0 => errors.add("inputs", "nothing_entered"),
            count if count > MAX_INPUTS => errors.add("inputs", "too_many_inputs"),
            _ => {}
        }
        let mut seen = HashSet::new();
        let mut inputs = Vec::new();
        for (index, input) in self.sent() {
            let key = list_key("inputs", index, "product");
            match input.product_id {
                None => errors.add(key, "required"),
                id if id == self.product_id => errors.add(key, "own_input"),
                Some(id) if !seen.insert(id) => errors.add(key, "repeated_input"),
                Some(_) => {}
            }
            match (parse_quantity(&input.quantity), input.product_id) {
                (Err(code), _) => errors.add(list_key("inputs", index, "quantity"), code),
                (Ok(quantity), Some(product_id)) => inputs.push(ProductionInput {
                    product_id,
                    quantity,
                    unit: Some(input.unit.trim().to_owned()).filter(|unit| !unit.is_empty()),
                }),
                _ => {}
            }
        }
        match (date, self.product_id, quantity) {
            (Some(date), Some(product_id), Some(quantity)) if errors.is_empty() => {
                Ok(ProductionRequest {
                    date,
                    memo,
                    product_id,
                    quantity,
                    inputs: Some(inputs),
                })
            }
            _ => Err(errors),
        }
    }

    /// What `products` say is wrong with the order: a product that is inactive or no longer
    /// there, part of a piece, and a unit that does not convert exactly (`inputs[i].unit`).
    pub fn check_products(&self, products: &[ProductDto]) -> FormErrors {
        let mut errors = FormErrors::default();
        let output = active_product(&mut errors, "product".to_owned(), self.product_id, products);
        if let (Some(output), Ok(quantity)) = (output, parse_quantity(&self.quantity))
            && part_of_a_piece(quantity, &output.unit)
        {
            errors.add("quantity", "whole_pieces");
        }
        for (index, input) in self.sent() {
            let key = list_key("inputs", index, "product");
            let product = active_product(&mut errors, key, input.product_id, products);
            if let (Some(product), Ok(quantity)) = (product, parse_quantity(&input.quantity)) {
                check_unit(&mut errors, "inputs", index, quantity, &input.unit, product);
            }
        }
        errors
    }

    /// Everything the app can tell is wrong with the order before it is sent.
    pub fn check(&self, products: &[ProductDto]) -> FormErrors {
        let mut errors = self.check_products(products);
        if let Err(more) = self.to_request() {
            errors.merge(more);
        }
        errors
    }
}

/// What one unit cost, in minor units: `total × 1000 / thousandths`, half away from zero. It is
/// only shown, never recorded. `None` when the quantity is not positive or it does not fit.
pub fn unit_cost(total: i64, quantity: Quantity) -> Option<i64> {
    if !quantity.is_positive() {
        return None;
    }
    let made = i128::from(quantity.milli());
    let twice = i128::from(total) * 2_000;
    let half = if total < 0 { -made } else { made };
    i64::try_from((twice + half) / (made * 2)).ok()
}

/// An order the API recorded.
#[derive(Debug)]
pub struct PostedProduction {
    pub operation_id: Uuid,
    /// What the inputs cost, in minor units of the base currency.
    pub total_cost: i64,
    /// Only to show it: the goods are worth `total_cost`.
    pub unit_cost: Option<i64>,
    pub operation: OperationDetailDto,
}

impl From<PostedOperationResponse> for PostedProduction {
    fn from(response: PostedOperationResponse) -> PostedProduction {
        let operation = response.operation;
        let made = Made::of(&operation);
        PostedProduction {
            operation_id: operation.header.id,
            total_cost: made.as_ref().map_or(0, |made| made.total_cost),
            unit_cost: made.and_then(|made| made.unit_cost()),
            operation,
        }
    }
}

/// Checks and records `form`. A refusal that names an input lands on its line of the form: on
/// `inputs[i].quantity` when there is not enough stock, on `inputs[i].product` otherwise.
pub async fn post_production(
    client: &ApiClient,
    form: &ProductionForm,
) -> Result<PostedProduction, PostError> {
    let request = form.to_request().map_err(PostError::Invalid)?;
    client
        .production(&request)
        .await
        .map(PostedProduction::from)
        .map_err(|error| {
            let error = on_form_line(error, form.sent().map(|(index, _)| index));
            let mut refused = refusal_in("inputs", error);
            if let PostError::Invalid(errors) = &mut refused {
                // The API has no code of its own for this one; the user has to be told what to do.
                if errors.get("form_detail") == Some(NO_COST_MESSAGE) {
                    errors.0.remove("form_detail");
                    errors.0.insert("form".into(), "order_without_cost".into());
                }
                // Other documents show these on their serial numbers; an order has none.
                for index in 0..form.inputs.len() {
                    let serials = list_key("inputs", index, "serials");
                    if errors.0.remove(&serials).is_some() {
                        errors.add(list_key("inputs", index, "product"), "line_refused");
                    }
                }
            }
            refused
        })
}

/// Whether an order that failed with `error` may be recorded all the same: the server did not
/// say, so sending it again could record it twice.
pub fn may_be_recorded(error: &ClientError) -> bool {
    match error {
        ClientError::Timeout | ClientError::Network(_) | ClientError::Decode(_) => true,
        ClientError::Api { status, .. } => *status >= 500,
        _ => false,
    }
}

/// The latest production orders, newest first, cancelled ones included.
pub async fn latest_orders(client: &ApiClient) -> Result<Vec<OperationDto>, ClientError> {
    recent_operations(client, OperationKind::Production).await
}

/// What an order made and what it cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub product_id: Option<Uuid>,
    /// The product's name when the order was recorded.
    pub name: String,
    pub quantity: Quantity,
    /// In minor units of the base currency.
    pub total_cost: i64,
}

impl Made {
    /// The output line of `order`.
    fn of(order: &OperationDetailDto) -> Option<Made> {
        let line = order
            .lines
            .iter()
            .find(|line| line.production_role == Some(ProductionRole::Output))?;
        Some(Made {
            product_id: line.product_id,
            name: line.description.clone(),
            quantity: line.quantity?,
            total_cost: line.cost_base,
        })
    }

    fn unit_cost(&self) -> Option<i64> {
        unit_cost(self.total_cost, self.quantity)
    }
}

/// What each of the orders `ids` made. The list of operations does not say, so this is one
/// request for each, at most [`PARALLEL_DETAILS`] at a time.
pub async fn made_by(client: &ApiClient, ids: Vec<Uuid>) -> Result<Vec<(Uuid, Made)>, ClientError> {
    let mut waiting = ids.into_iter();
    let mut running = JoinSet::new();
    let mut found = Vec::new();
    loop {
        while running.len() < PARALLEL_DETAILS
            && let Some(id) = waiting.next()
        {
            let client = client.clone();
            running.spawn(async move { client.operation(id).await });
        }
        let Some(answer) = running.join_next().await else {
            return Ok(found);
        };
        let order = answer
            .expect("a request neither panics nor is cancelled")?
            .operation;
        if let Some(made) = Made::of(&order) {
            found.push((order.header.id, made));
        }
    }
}

/// Puts the order just `posted` among the `recent` ones, in the API's order: newest date first,
/// then the last recorded.
pub fn keep_posted(recent: &mut Vec<OperationDto>, posted: OperationDto) {
    recent.retain(|order| order.id != posted.id);
    let place = recent
        .iter()
        .position(|order| (order.date, order.id) < (posted.date, posted.id))
        .unwrap_or(recent.len());
    recent.insert(place, posted);
    recent.truncate(RECENT_LIMIT as usize);
}

/// An order in the list. What it made and cost is empty until its details are loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderRow {
    pub id: Uuid,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub product: String,
    /// Such as `10 pza`.
    pub quantity: String,
    /// Such as `$497.00`.
    pub total_cost: String,
    pub unit_cost: String,
    /// `Messages.label-text` key: `active` or `cancelled`.
    pub status_key: &'static str,
}

/// The orders for the list; `made` is what is known of them and `base` the base currency.
pub fn order_rows(
    recent: &[OperationDto],
    made: &HashMap<Uuid, Made>,
    products: &[ProductDto],
    base: Currency,
) -> Vec<OrderRow> {
    recent
        .iter()
        .map(|order| {
            let row = OrderRow {
                id: order.id,
                date: order.date.to_string(),
                status_key: order.status.key(),
                ..OrderRow::default()
            };
            let Some(made) = made.get(&order.id) else {
                return row;
            };
            OrderRow {
                product: made.name.clone(),
                quantity: with_unit(made.quantity, made.product_id, products),
                total_cost: cost_text(made.total_cost, base),
                unit_cost: made
                    .unit_cost()
                    .map(|cost| cost_text(cost, base))
                    .unwrap_or_default(),
                ..row
            }
        })
        .collect()
}

/// An amount with its symbol, which is the same in both languages.
fn cost_text(amount: i64, base: Currency) -> String {
    money(amount, base, Lang::En)
}

/// `quantity` with the unit of its product, such as `10 pza`.
pub(super) fn with_unit(
    quantity: Quantity,
    product_id: Option<Uuid>,
    products: &[ProductDto],
) -> String {
    let unit = find_product(products, product_id).map_or("", |product| product.unit.as_str());
    format!("{} {unit}", format_quantity(quantity))
        .trim_end()
        .to_owned()
}

fn find_product(products: &[ProductDto], id: Option<Uuid>) -> Option<&ProductDto> {
    products.iter().find(|product| Some(product.id) == id)
}

/// What the orders tab loaded, and how its drop-downs map to ids. The products and recipes are in
/// [`super::production::ProductionData`].
#[derive(Debug, Default)]
pub(super) struct OrderData {
    /// The product on the form and the recipe its inputs came from, if it has one.
    product: Option<Uuid>,
    recipe: Option<RecipeDto>,
    /// The ids behind the product drop-downs after their first entry ("Choose a product").
    output_ids: Vec<Uuid>,
    input_ids: Vec<Uuid>,
    recent: Vec<OperationDto>,
    /// What each order of `recent` made, once asked for. It never changes: cancelling an order
    /// only changes its status.
    made: HashMap<Uuid, Made>,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
}

/// The errors of the header and the message of the footer. Errors on fields only still show a
/// message there, because the field may be scrolled out of view.
fn order_errors(errors: &FormErrors) -> OrderErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    OrderErrors {
        date: get("date"),
        product: get("product"),
        quantity: get("quantity"),
        memo: get("memo"),
        inputs: get("inputs"),
        form: match errors.get("form") {
            Some(code) => code.into(),
            None if errors.is_empty() => "".into(),
            None => "order_not_posted".into(),
        },
        form_detail: get("form_detail"),
    }
}

/// Whether `shown` already has these `texts`: a drop-down whose choices stay the same is left
/// alone while the user types elsewhere.
fn same_texts(shown: &ModelRc<SharedString>, texts: &[SharedString]) -> bool {
    shown.row_count() == texts.len() && shown.iter().zip(texts).all(|(old, new)| old == *new)
}

/// Whether the two are different recipes, or one saved again.
fn recipe_changed(old: Option<&RecipeDto>, new: Option<&RecipeDto>) -> bool {
    let version = |recipe: &RecipeDto| (recipe.product_id, recipe.updated_at);
    old.map(version) != new.map(version)
}

impl Controller {
    pub(super) fn wire_orders(&self, app: &AppWindow) {
        let orders = app.global::<Orders>();
        let this = self.clone();
        orders.on_choose_product(move || this.choose_order_product());
        let this = self.clone();
        orders.on_quantity_edited(move || this.order_quantity_edited());
        let this = self.clone();
        orders.on_choose_input(move |row| this.choose_order_input(row));
        let this = self.clone();
        orders.on_line_edited(move |row| this.order_line_edited(row));
        let this = self.clone();
        orders.on_choose_unit(move |row| this.choose_order_unit(row));
        let this = self.clone();
        orders.on_add_line(move || this.add_order_line());
        let this = self.clone();
        orders.on_remove_line(move |row| this.remove_order_line(row));
        let this = self.clone();
        orders.on_clear(move || {
            this.with_window(|app| {
                app.global::<Orders>().set_posted_quantity("".into());
                this.new_order(app);
            });
            this.next_corrected_order();
        });
        let this = self.clone();
        orders.on_post(move || this.post_order());
        let this = self.clone();
        orders.on_create_recipe(move || {
            let product = this.lock().orders.product;
            this.start_recipe_for(product);
        });
        let this = self.clone();
        orders.on_record_shrinkage(move || this.record_shrinkage());
    }

    /// Loads the latest orders: the list first, then what each order it does not know yet made,
    /// so neither the form nor the list waits for the details.
    pub(super) fn load_orders(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.orders.generation += 1;
            inner.orders.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                latest_orders(&client).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().orders.generation != generation {
                    return;
                }
                match result {
                    Ok(recent) => {
                        let unknown = this.keep_recent(recent);
                        this.with_window(|app| {
                            app.global::<Orders>().set_loaded(true);
                            this.render_order_rows(app);
                        });
                        if !unknown.is_empty() {
                            this.load_made(unknown, generation);
                        }
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Keeps the `recent` orders and gives the ones whose details are still to be loaded.
    fn keep_recent(&self, recent: Vec<OperationDto>) -> Vec<Uuid> {
        let mut inner = self.lock();
        let data = &mut inner.orders;
        let listed: Vec<Uuid> = recent.iter().map(|order| order.id).collect();
        data.recent = recent;
        data.made.retain(|id, _| listed.contains(id));
        listed
            .into_iter()
            .filter(|id| !data.made.contains_key(id))
            .collect()
    }

    /// Loads what the orders `ids` made, for the list of load `generation`.
    fn load_made(&self, ids: Vec<Uuid>, generation: u64) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                made_by(&client, ids).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().orders.generation != generation {
                    return;
                }
                match result {
                    Ok(made) => {
                        this.lock().orders.made.extend(made);
                        this.with_window(|app| this.render_order_rows(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Another screen opened: loads still running are dropped.
    pub(super) fn leave_orders(&self) {
        self.lock().orders.generation += 1;
    }

    /// Empties the tab: after a sign-out.
    pub(super) fn reset_orders(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let generation = inner.orders.generation + 1;
            inner.orders = OrderData {
                generation,
                ..OrderData::default()
            };
        }
        let orders = app.global::<Orders>();
        orders.set_showing_recipes(false);
        orders.set_loaded(false);
        orders.set_rows(ModelRc::default());
        orders.set_product_index(0);
        orders.set_without_recipe(false);
        orders.set_quantity("".into());
        orders.set_memo("".into());
        orders.set_lines(ModelRc::default());
        orders.set_product_names(ModelRc::default());
        orders.set_input_names(ModelRc::default());
        orders.set_errors(OrderErrors::default());
        orders.set_posted_quantity("".into());
        orders.set_correction_waiting(false);
    }

    /// Puts a new, empty order on the form: today, one line.
    pub(super) fn new_order(&self, app: &AppWindow) {
        self.correction_left_form(CorrectionForm::Production);
        let form = ProductionForm {
            date: today(),
            ..ProductionForm::default()
        };
        self.put_order(app, form);
        app.global::<Orders>().set_correction_waiting(false);
    }

    /// Puts `form` on the form, without errors.
    fn put_order(&self, app: &AppWindow, mut form: ProductionForm) {
        let orders = app.global::<Orders>();
        orders.set_date(form.date.as_str().into());
        orders.set_quantity(form.quantity.as_str().into());
        orders.set_memo(form.memo.as_str().into());
        orders.set_errors(OrderErrors::default());
        let recipe = self.recipe_of(form.product_id);
        form.plan(recipe.as_ref());
        self.lock().orders.recipe = recipe;
        self.show_order(app, form, Some(&FormErrors::default()));
    }

    /// The products were just loaded: a corrected order (§7.7) waiting for this screen goes on the
    /// form, with the products that can no longer be used marked on their lines. It never takes
    /// the place of an order being typed: a message asks to record or clear that one first.
    pub(super) fn place_corrected_order(&self, app: &AppWindow) {
        if !self.corrected_order_staged() {
            return;
        }
        let orders = app.global::<Orders>();
        if !self.read_order(app).is_blank() {
            if !orders.get_correction_waiting() {
                orders.set_correction_waiting(true);
                orders.set_showing_recipes(false);
            }
            return;
        }
        let draft = self.take_correction(|draft| matches!(draft, CorrectionDraft::Production(_)));
        let Some(CorrectionDraft::Production(form)) = draft else {
            return;
        };
        let errors = form.check_products(&self.lock().production.products);
        self.put_order(app, form);
        self.show_order_errors(app, &errors);
        self.correction_on_form(CorrectionForm::Production, Screen::Production);
        orders.set_posted_quantity("".into());
        orders.set_correction_waiting(false);
        orders.set_showing_recipes(false);
    }

    /// Whether a corrected order waits for this screen.
    fn corrected_order_staged(&self) -> bool {
        self.staged_correction(|draft| {
            matches!(draft, CorrectionDraft::Production(_)).then_some(())
        })
        .is_some()
    }

    /// The form was emptied: a corrected order that waited for it goes on it, once the products
    /// are read again.
    fn next_corrected_order(&self) {
        if self.corrected_order_staged() {
            self.load_production();
        }
    }

    /// The loaded recipe of `product_id`.
    fn recipe_of(&self, product_id: Option<Uuid>) -> Option<RecipeDto> {
        self.lock()
            .production
            .recipes
            .iter()
            .find(|recipe| Some(recipe.product_id) == product_id)
            .cloned()
    }

    /// The products or recipes changed, or the language did: the form keeps what it points at by
    /// id, and follows its recipe if that was saved again or deleted.
    pub(super) fn render_orders(&self, app: &AppWindow) {
        let mut form = self.read_order(app);
        let new = self.recipe_of(form.product_id);
        let old = self.lock().orders.recipe.clone();
        if recipe_changed(old.as_ref(), new.as_ref()) {
            form.follow(old.as_ref(), new.as_ref());
            let errors = form.scale(new.as_ref());
            self.lock().orders.recipe = new;
            self.show_order(app, form, Some(&errors));
        } else {
            form.plan(new.as_ref());
            self.show_order(app, form, None);
        }
        self.render_order_rows(app);
    }

    fn render_order_rows(&self, app: &AppWindow) {
        let Some(base) = self.base_currency() else {
            return;
        };
        let messages = app.global::<Messages>();
        let rows = {
            let inner = self.lock();
            let data = &inner.orders;
            order_rows(&data.recent, &data.made, &inner.production.products, base)
        };
        let cells = |row: OrderRow| {
            let status = messages.invoke_label_text(row.status_key.into());
            let texts: [SharedString; 6] = [
                row.date.into(),
                row.product.into(),
                row.quantity.into(),
                row.total_cost.into(),
                row.unit_cost.into(),
                status,
            ];
            model(texts.into_iter().map(StandardListViewItem::from).collect())
        };
        app.global::<Orders>()
            .set_rows(model(rows.into_iter().map(cells).collect()));
    }

    /// The order on screen, without what its recipe plans.
    fn read_order(&self, app: &AppWindow) -> ProductionForm {
        let orders = app.global::<Orders>();
        let corrected = self.holds_correction(CorrectionForm::Production);
        let inner = self.lock();
        let data = &inner.orders;
        ProductionForm {
            corrected,
            date: orders.get_date().into(),
            product_id: id_at(&data.output_ids, orders.get_product_index(), 1),
            quantity: orders.get_quantity().into(),
            memo: orders.get_memo().into(),
            inputs: orders
                .get_lines()
                .iter()
                .map(|line| ProductionInputForm {
                    product_id: id_at(&data.input_ids, line.product_index, 1),
                    unit: unit_at(&line.units, line.unit_index),
                    quantity: line.quantity.into(),
                    chosen_unit: line.chosen_unit.into(),
                    edited: line.edited,
                    ..ProductionInputForm::default()
                })
                .collect(),
        }
    }

    /// Shows the product and the inputs of `form`, which is planned, with what the drop-downs
    /// offer. `errors` take the place of the ones on the lines; without them each line keeps its
    /// own.
    fn show_order(&self, app: &AppWindow, mut form: ProductionForm, errors: Option<&FormErrors>) {
        if form.inputs.is_empty() {
            form.inputs.push(ProductionInputForm::default());
        }
        let messages = app.global::<Messages>();
        let orders = app.global::<Orders>();
        let first = messages.invoke_label_text("choose_product".into());
        let names = |offered: &[&ProductDto]| -> Vec<SharedString> {
            std::iter::once(first.clone())
                .chain(
                    offered
                        .iter()
                        .map(|product| choice_name(product, &messages)),
                )
                .collect()
        };
        let used: Vec<Uuid> = form
            .inputs
            .iter()
            .filter_map(|input| input.product_id)
            .collect();
        let shown = orders.get_lines();
        let in_place = shown.row_count() == form.inputs.len();

        let mut guard = self.lock();
        let inner = &mut *guard;
        let (products, data) = (&inner.production.products, &mut inner.orders);
        let outputs = recipe_outputs(products, form.product_id);
        let inputs = recipe_inputs(products, &used);
        let (output_names, input_names) = (names(&outputs), names(&inputs));
        data.output_ids = outputs.iter().map(|product| product.id).collect();
        data.input_ids = inputs.iter().map(|product| product.id).collect();
        data.product = form.product_id;
        let line = |(row, input): (usize, &ProductionInputForm)| {
            let old = shown.row_data(row).filter(|_| in_place).unwrap_or_default();
            let error = |field: &str, kept: &SharedString| match errors {
                Some(errors) => errors
                    .get(&list_key("inputs", row, field))
                    .unwrap_or_default()
                    .into(),
                None => kept.clone(),
            };
            let (units, unit_index) =
                unit_choice(find_product(products, input.product_id), &input.unit);
            let planned = input
                .planned
                .map(|planned| format!("{} {}", format_quantity(planned), input.planned_unit));
            let product_index = index_of(&data.input_ids, input.product_id, 1);
            OrderLine {
                product_index,
                picked_index: product_index,
                chosen_unit: input.chosen_unit.as_str().into(),
                quantity: input.quantity.as_str().into(),
                product_error: error("product", &old.product_error),
                quantity_error: error("quantity", &old.quantity_error),
                unit_error: error("unit", &old.unit_error),
                units: if same_texts(&old.units, &units) {
                    old.units
                } else {
                    model(units)
                },
                unit_index,
                edited: input.edited,
                planned: planned.unwrap_or_default().into(),
                variance: input.variance().unwrap_or_default().into(),
            }
        };
        let lines: Vec<OrderLine> = form.inputs.iter().enumerate().map(line).collect();
        let product_index = index_of(&data.output_ids, form.product_id, 1);
        let unit: SharedString = find_product(products, form.product_id)
            .map(|product| product.unit.as_str())
            .unwrap_or_default()
            .into();
        let without_recipe = form.product_id.is_some() && data.recipe.is_none();
        drop(guard);

        if !same_texts(&orders.get_product_names(), &output_names) {
            orders.set_product_names(model(output_names));
        }
        orders.set_product_index(product_index);
        orders.set_quantity_unit(unit);
        orders.set_without_recipe(without_recipe);
        if !same_texts(&orders.get_input_names(), &input_names) {
            orders.set_input_names(model(input_names));
        }
        if in_place {
            for (row, line) in lines.into_iter().enumerate() {
                shown.set_row_data(row, line);
            }
        } else {
            orders.set_lines(model(lines));
        }
    }

    /// The user picked what was made: the inputs of its recipe go on the form. Picking the same
    /// product again changes nothing.
    fn choose_order_product(&self) {
        self.with_window(|app| {
            let mut form = self.read_order(app);
            let (before, old) = {
                let inner = self.lock();
                (inner.orders.product, inner.orders.recipe.clone())
            };
            if form.product_id == before {
                return;
            }
            let new = self.recipe_of(form.product_id);
            form.choose(old.as_ref(), new.as_ref());
            let line_errors = form.scale(new.as_ref());
            self.lock().orders.recipe = new;
            let orders = app.global::<Orders>();
            let mut errors = orders.get_errors();
            errors.product = "".into();
            errors.quantity = "".into();
            errors.inputs = "".into();
            orders.set_errors(errors);
            self.show_order(app, form, Some(&line_errors));
        });
    }

    fn order_quantity_edited(&self) {
        self.with_window(|app| {
            let mut form = self.read_order(app);
            let recipe = self.lock().orders.recipe.clone();
            let line_errors = form.scale(recipe.as_ref());
            let orders = app.global::<Orders>();
            let mut errors = orders.get_errors();
            errors.quantity = "".into();
            orders.set_errors(errors);
            self.show_order(app, form, Some(&line_errors));
        });
    }

    /// The user picked the input of line `row`. The drop-down also says so when the choice is
    /// the one it had, which changes nothing.
    fn choose_order_input(&self, row: i32) {
        self.change_order_line(row, |form, row, line, data| {
            let picked = form.inputs[row].product_id;
            form.inputs[row].product_id = id_at(&data.orders.input_ids, line.picked_index, 1);
            let product = find_product(&data.production.products, picked);
            form.pick(row, product, data.orders.recipe.as_ref());
        });
    }

    fn choose_order_unit(&self, row: i32) {
        self.change_order_line(row, |form, row, _, data| {
            let input = &mut form.inputs[row];
            input.chosen_unit.clone_from(&input.unit);
            form.typed(row, data.orders.recipe.as_ref());
        });
    }

    fn order_line_edited(&self, row: i32) {
        self.change_order_line(row, |form, row, _, data| {
            form.typed(row, data.orders.recipe.as_ref());
        });
    }

    /// Applies `change` to line `row`, which loses its errors. When the recipe is to fill the line
    /// in but plans too little of it, the line says why it is empty.
    fn change_order_line(
        &self,
        row: i32,
        change: impl FnOnce(&mut ProductionForm, usize, &OrderLine, &Inner),
    ) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Orders>().get_lines();
        let mut form = self.read_order(&app);
        let Some((row, mut line)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, lines.row_data(row)?)))
        else {
            return;
        };
        let planned = {
            let inner = self.lock();
            let recipe = inner.orders.recipe.as_ref();
            form.plan(recipe);
            change(&mut form, row, &line, &inner);
            form.plan(recipe)
        };
        line.product_error = "".into();
        line.quantity_error = planned
            .get(&list_key("inputs", row, "quantity"))
            .unwrap_or_default()
            .into();
        line.unit_error = "".into();
        lines.set_row_data(row, line);
        self.show_order(&app, form, None);
    }

    fn add_order_line(&self) {
        self.with_window(|app| {
            let orders = app.global::<Orders>();
            let mut lines: Vec<OrderLine> = orders.get_lines().iter().collect();
            if lines.len() < MAX_INPUTS {
                lines.push(OrderLine::default());
                orders.set_lines(model(lines));
            }
        });
    }

    fn remove_order_line(&self, row: i32) {
        self.with_window(|app| {
            let orders = app.global::<Orders>();
            let mut lines: Vec<OrderLine> = orders.get_lines().iter().collect();
            let Some(row) = usize::try_from(row).ok().filter(|row| *row < lines.len()) else {
                return;
            };
            lines.remove(row);
            if lines.is_empty() {
                lines.push(OrderLine::default());
            }
            orders.set_lines(model(lines));
        });
    }

    fn show_order_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let orders = app.global::<Orders>();
        orders.set_errors(order_errors(errors));
        let lines = orders.get_lines();
        for row in 0..lines.row_count() {
            let Some(mut line) = lines.row_data(row) else {
                continue;
            };
            let get = |field: &str| {
                errors
                    .get(&list_key("inputs", row, field))
                    .unwrap_or_default()
            };
            line.product_error = get("product").into();
            line.quantity_error = get("quantity").into();
            line.unit_error = get("unit").into();
            lines.set_row_data(row, line);
        }
    }

    /// Abnormal waste is not part of an order (owner decision D9-A): opens the inventory
    /// adjustments with the shrinkage kind chosen, or says that another adjustment is being typed
    /// there. The order on the form stays there.
    fn record_shrinkage(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let key = Screen::Adjustments.key();
        app.set_current_screen(key.into());
        self.navigate(key);
        if !self.choose_shrinkage(&app) {
            self.fail(UiError::Message {
                code: "adjustment_in_progress".to_owned(),
                fallback: String::new(),
            });
        }
    }

    /// Records the order on the form. `busy` is set before anything is sent and checked first, so
    /// a second click sends nothing. Once recorded, the order is in the list at once and the form
    /// is empty for the next one.
    ///
    /// When the server did not say whether it recorded the order, the form stays as it was, its
    /// message says so and the list is reloaded: the user sees whether the order is there before
    /// sending it again.
    fn post_order(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let form = self.read_order(&app);
        let products: Vec<ProductDto> = self
            .lock()
            .production
            .products
            .iter()
            .filter_map(copy)
            .collect();
        let errors = form.check(&products);
        self.show_order_errors(&app, &errors);
        app.global::<Orders>().set_posted_quantity("".into());
        if !errors.is_empty() {
            return;
        }
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match post_production(&client, &form).await {
                    Ok(posted) => Ok(posted),
                    Err(PostError::Invalid(errors)) => Err(Err(errors)),
                    Err(PostError::Failed(error)) if may_be_recorded(&error) => {
                        let mut errors = FormErrors::default();
                        errors.add("form", "order_unconfirmed");
                        Err(Err(errors))
                    }
                    Err(PostError::Failed(error)) => Err(Ok(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))),
                }
            },
            move |result: Result<PostedProduction, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let on_screen =
                    Screen::from_key(&app.get_current_screen()) == Some(Screen::Production);
                match result {
                    Ok(posted) => {
                        this.new_order(&app);
                        this.show_posted(&app, posted);
                        if on_screen {
                            this.load_orders();
                            this.next_corrected_order();
                        }
                    }
                    Err(Err(errors)) => {
                        this.show_order_errors(&app, &errors);
                        if on_screen {
                            // The server knows something the app does not.
                            this.load_production();
                            this.load_orders();
                        } else {
                            this.fail(left_behind(&errors));
                        }
                    }
                    Err(Ok(error)) => this.fail(error),
                }
            },
        );
    }

    /// Says what the order just recorded cost and puts it in the list.
    fn show_posted(&self, app: &AppWindow, posted: PostedProduction) {
        let Some(base) = self.base_currency() else {
            return;
        };
        if let Some(made) = Made::of(&posted.operation) {
            let quantity = with_unit(
                made.quantity,
                made.product_id,
                &self.lock().production.products,
            );
            let each = posted.unit_cost.map(|cost| cost_text(cost, base));
            let orders = app.global::<Orders>();
            orders.set_posted_product(made.name.as_str().into());
            orders.set_posted_total(cost_text(posted.total_cost, base).into());
            orders.set_posted_unit_cost(each.unwrap_or_default().into());
            orders.set_posted_quantity(quantity.into());
            self.lock().orders.made.insert(posted.operation_id, made);
        }
        keep_posted(&mut self.lock().orders.recent, posted.operation.header);
        self.render_order_rows(app);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Router;
    use axum::extract::Request;
    use axum::http::{Method, StatusCode};
    use axum::response::{IntoResponse, Response};
    use chrono::DateTime;
    use gridflow_store::ProductKind;

    use super::*;
    use crate::bridge::Bridge;
    use crate::controller::catalogs::{ProductForm, create_product, update_product};
    use crate::controller::documents::{
        DocumentForm, DocumentKind, LineForm, PaymentForm, TaxChoice, post_document,
    };
    use crate::controller::production::{RecipeForm, RecipeLineForm, save_recipe};
    use crate::controller::tests::{GateStore, signed_in_app};
    use crate::paths::AppPaths;
    use crate::prefs::Prefs;
    use crate::secrets::MemoryStore;
    use crate::ui_common::{on_ui_thread, wait_until};
    use crate::{Adjustments, Operations, Recipes};

    const FLOUR: i32 = 2;
    const EGG: i32 = 3;
    const BUTTER: i32 = 4;
    const MARGARINE: i32 = 5;

    fn product(name: &str, kind: ProductKind, unit: &str) -> ProductDto {
        ProductDto {
            id: Uuid::now_v7(),
            sku: None,
            name: name.into(),
            kind,
            serial_tracked: false,
            unit: unit.into(),
            revenue_category_id: None,
            active: true,
            on_hand: Quantity::ZERO,
            stock_value_base: 0,
        }
    }

    fn recipe(products: &[ProductDto]) -> RecipeDto {
        let line = |line_no: i32, index: i32, quantity: &str, unit: &str| {
            let product = &products[index as usize - 1];
            let quantity = Quantity::parse(quantity).unwrap();
            RecipeLineDto {
                line_no,
                product_id: product.id,
                name: product.name.clone(),
                quantity,
                unit: unit.into(),
                stock_quantity: convert_quantity(quantity, unit, &product.unit).unwrap(),
                stock_unit: product.unit.clone(),
            }
        };
        RecipeDto {
            product_id: products[0].id,
            name: products[0].name.clone(),
            unit: "pza".into(),
            yield_quantity: Quantity::parse("2").unwrap(),
            notes: String::new(),
            lines: vec![
                line(0, FLOUR, "500", "g"),
                line(1, EGG, "6", "pza"),
                line(2, BUTTER, "0.25", "kg"),
            ],
            updated_at: DateTime::UNIX_EPOCH,
            updated_by: Uuid::nil(),
        }
    }

    /// The order form over a catalog in memory, with nobody signed in, and the cake picked.
    fn cake_form() -> (tempfile::TempDir, AppWindow, Controller) {
        let dir = tempfile::TempDir::new().unwrap();
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            AppPaths::at(dir.path()),
            Prefs::default(),
            Some(Arc::new(MemoryStore::new())),
        );
        let raw = ProductKind::RawMaterial;
        let products = vec![
            product("Pastel", ProductKind::FinishedGood, "pza"),
            product("Harina", raw, "kg"),
            product("Huevo", raw, "pza"),
            product("Mantequilla", raw, "g"),
            product("Margarina", raw, "g"),
        ];
        {
            let mut inner = controller.lock();
            inner.production.recipes = vec![recipe(&products)];
            inner.production.products = products;
        }
        controller.new_order(&app);
        let orders = app.global::<Orders>();
        orders.set_product_index(1);
        orders.invoke_choose_product();
        (dir, app, controller)
    }

    fn cakes(app: &AppWindow, quantity: &str) {
        let orders = app.global::<Orders>();
        orders.set_quantity(quantity.into());
        orders.invoke_quantity_edited();
    }

    fn pick(app: &AppWindow, row: usize, index: i32) {
        let orders = app.global::<Orders>();
        let mut line = orders.get_lines().row_data(row).unwrap();
        line.product_index = index;
        orders.get_lines().set_row_data(row, line);
        orders.invoke_choose_input(row as i32);
    }

    fn pick_unit(app: &AppWindow, row: usize, index: i32) {
        let orders = app.global::<Orders>();
        let mut line = orders.get_lines().row_data(row).unwrap();
        line.unit_index = index;
        orders.get_lines().set_row_data(row, line);
        orders.invoke_choose_unit(row as i32);
    }

    fn amount(app: &AppWindow, row: usize) -> (String, String) {
        let line = app.global::<Orders>().get_lines().row_data(row).unwrap();
        let unit = unit_at(&line.units, line.unit_index);
        (line.quantity.into(), unit)
    }

    fn is(quantity: &str, unit: &str) -> (String, String) {
        (quantity.into(), unit.into())
    }

    #[test]
    fn same_ingredient_picked_again_still_follows_the_recipe() {
        on_ui_thread(|| {
            let (_dir, app, _controller) = cake_form();
            cakes(&app, "10");
            assert_eq!(amount(&app, 0), is("2500", "g"));
            pick(&app, 0, FLOUR);
            cakes(&app, "20");
            assert_eq!(amount(&app, 0), is("5000", "g"));
        });
    }

    #[test]
    fn an_ingredient_picked_too_small_to_scale_says_why_it_is_empty() {
        on_ui_thread(|| {
            let (_dir, app, controller) = cake_form();
            if let Some(recipe) = &mut controller.lock().orders.recipe {
                recipe.yield_quantity = Quantity::from_milli(10_000);
                recipe.lines[2].stock_quantity = Quantity::from_milli(1);
            }
            cakes(&app, "1");
            let error = |row: usize| -> String {
                let line = app.global::<Orders>().get_lines().row_data(row).unwrap();
                line.quantity_error.into()
            };
            assert_eq!(error(2), "too_little");
            pick(&app, 2, EGG);
            assert_eq!(
                (amount(&app, 2).0.as_str(), error(2)),
                ("0.6", String::new())
            );
            pick(&app, 2, BUTTER);
            assert_eq!(amount(&app, 2).0, "");
            assert_eq!(error(2), "too_little");
            assert_eq!(error(0), "");

            let orders = app.global::<Orders>();
            let mut line = orders.get_lines().row_data(2).unwrap();
            line.quantity = "1".into();
            orders.get_lines().set_row_data(2, line);
            orders.invoke_line_edited(2);
            assert_eq!(error(2), "");
        });
    }

    #[test]
    fn number_and_unit_stay_together_through_another_ingredient() {
        on_ui_thread(|| {
            let (_dir, app, _controller) = cake_form();
            cakes(&app, "10");
            for through in [EGG, 0] {
                pick(&app, 2, through);
                pick(&app, 2, BUTTER);
                assert_eq!(amount(&app, 2), is("1.25", "kg"));
            }
            pick(&app, 2, MARGARINE);
            assert_eq!(amount(&app, 2), is("1.25", "kg"));
            cakes(&app, "20");
            assert_eq!(amount(&app, 2), is("1.25", "kg"));
            pick(&app, 2, EGG);
            pick(&app, 2, MARGARINE);
            assert_eq!(amount(&app, 2).0, "");
            pick(&app, 2, BUTTER);
            assert_eq!(amount(&app, 2), is("2.5", "kg"));
        });
    }

    #[test]
    fn unit_picked_before_the_quantity_is_the_one_filled() {
        on_ui_thread(|| {
            let (_dir, app, _controller) = cake_form();
            pick_unit(&app, 0, 0);
            assert_eq!(amount(&app, 0), is("", "kg"));
            cakes(&app, "10");
            assert_eq!(amount(&app, 0), is("2.5", "kg"));
            cakes(&app, "");
            assert_eq!(amount(&app, 0).0, "");
            cakes(&app, "4");
            assert_eq!(amount(&app, 0), is("1", "kg"));
        });
    }

    #[test]
    fn shrinkage_leaves_a_count_being_typed_alone() {
        on_ui_thread(|| {
            let (_dir, app, controller) = cake_form();
            app.set_can_write(true);
            let orders = app.global::<Orders>();
            let adjustments = app.global::<Adjustments>();
            orders.invoke_record_shrinkage();
            assert!(adjustments.get_shrinkage());
            assert_eq!(app.get_toast_code(), "");

            adjustments.set_kind_index(1);
            adjustments.invoke_edited("kind".into());
            orders.invoke_record_shrinkage();
            assert!(adjustments.get_shrinkage());

            adjustments.set_kind_index(1);
            adjustments.set_direction_index(1);
            adjustments.invoke_edited("kind".into());
            adjustments.invoke_edit_line(0, "value".into(), "250.00".into());
            orders.invoke_record_shrinkage();
            assert_eq!(app.get_current_screen(), "adjustments");
            assert_eq!(adjustments.get_kind_index(), 1);
            assert!(adjustments.get_takes_value());
            assert_eq!(app.get_toast_code(), "adjustment_in_progress");
            drop(controller);
        });
    }

    #[test]
    fn corrected_order_keeps_its_inputs_when_the_recipe_changes() {
        on_ui_thread(|| {
            let (_dir, app, controller) = cake_form();
            cakes(&app, "10");
            controller.correction_on_form(CorrectionForm::Production, Screen::Production);
            let mut changed = controller.lock().production.recipes.remove(0);
            changed.lines[0].product_id = Uuid::now_v7();
            changed.updated_at += chrono::TimeDelta::days(1);
            controller.lock().production.recipes.push(changed);
            controller.render_orders(&app);
            assert_eq!(app.global::<Orders>().get_lines().row_count(), 3);
            assert_eq!(amount(&app, 0), is("2500", "g"));
        });
    }

    #[test]
    fn corrected_order_never_rescales_a_line() {
        on_ui_thread(|| {
            let (_dir, app, controller) = cake_form();
            cakes(&app, "10");
            controller.correction_on_form(CorrectionForm::Production, Screen::Production);
            let orders = app.global::<Orders>();
            let amounts = |app: &AppWindow| -> Vec<_> {
                let rows = app.global::<Orders>().get_lines().row_count();
                (0..rows).map(|row| amount(app, row)).collect()
            };

            // Margarine and back to butter, which is in the recipe.
            pick(&app, 2, MARGARINE);
            pick(&app, 2, BUTTER);
            assert_eq!(amount(&app, 2), is("1.25", "kg"));
            pick(&app, 1, MARGARINE);
            orders.invoke_add_line();
            pick(&app, 3, EGG);
            assert_eq!(amount(&app, 3), is("", "pza"));
            assert_eq!(orders.get_lines().row_data(3).unwrap().planned, "30 pza");

            let before = amounts(&app);
            assert_eq!(before[0], is("2500", "g"));
            cakes(&app, "12");
            assert_eq!(amounts(&app), before);
            assert_eq!(orders.get_lines().row_data(3).unwrap().planned, "36 pza");
        });
    }

    async fn stock_eggs(client: &ApiClient) {
        let form = |name: &str, kind| ProductForm {
            name: name.into(),
            kind,
            unit: "pza".into(),
            ..ProductForm::default()
        };
        let cake = form("Pastel", ProductKind::FinishedGood);
        create_product(client, &cake).await.unwrap();
        let egg = form("Huevo", ProductKind::RawMaterial);
        let egg = create_product(client, &egg).await.unwrap();
        let products = client.products().await.unwrap().products;
        let purchase = DocumentForm {
            kind: DocumentKind::Purchase,
            date: "2026-01-04".into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: PaymentForm::Credit {
                due_date: String::new(),
            },
            lines: vec![LineForm {
                product_id: Some(egg),
                quantity: "30".into(),
                unit_price: "3.00".into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            }],
        };
        let base = Currency::parse("MXN").unwrap();
        post_document(client, &purchase, base, &products, &[])
            .await
            .unwrap();
    }

    /// Passes `request` on to the server at `origin`; the answer to a new order is lost.
    async fn lose_the_answer(
        origin: String,
        posts: Arc<AtomicUsize>,
        request: Request,
    ) -> Response {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let answer = reqwest::Client::new()
            .request(parts.method.clone(), format!("{origin}{}", parts.uri))
            .headers(parts.headers)
            .body(body)
            .send()
            .await
            .unwrap();
        let status = answer.status();
        if parts.method == Method::POST && parts.uri.path().ends_with("/production-orders") {
            assert_eq!(status, StatusCode::CREATED);
            posts.fetch_add(1, Ordering::SeqCst);
            return (StatusCode::GATEWAY_TIMEOUT, "<html>timeout</html>").into_response();
        }
        (status, answer.bytes().await.unwrap()).into_response()
    }

    #[test]
    fn unanswered_order_keeps_the_form_and_reloads_the_list() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            let client = controller.client().unwrap();
            let posts = Arc::new(AtomicUsize::new(0));
            let origin = client.base_url().origin().ascii_serialization();
            let counted = posts.clone();
            let address = controller.bridge.block_on(async {
                stock_eggs(&client).await;
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let router = Router::new().fallback(move |request: Request| {
                    lose_the_answer(origin.clone(), counted.clone(), request)
                });
                tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
                address
            });
            let url = gridflow_client::parse_server_url(&format!("http://{address}")).unwrap();
            let lossy = ApiClient::new(url).unwrap();
            lossy.set_token(client.token());
            controller.lock().session.as_mut().unwrap().client = lossy;

            app.set_current_screen("production".into());
            app.invoke_navigate("production".into());
            wait_until(&app, |app| {
                app.global::<Orders>().get_loaded() && app.global::<Recipes>().get_loaded()
            });
            let orders = app.global::<Orders>();
            orders.set_product_index(1);
            orders.invoke_choose_product();
            orders.set_date("2026-01-05".into());
            cakes(&app, "1");
            pick(&app, 0, 2);
            let mut line = orders.get_lines().row_data(0).unwrap();
            line.quantity = "3".into();
            orders.get_lines().set_row_data(0, line);
            orders.invoke_line_edited(0);

            orders.invoke_post();
            assert!(app.get_busy());
            wait_until(&app, |app| {
                !app.get_busy() && app.global::<Orders>().get_rows().row_count() == 1
            });
            assert_eq!(posts.load(Ordering::SeqCst), 1);
            assert_eq!(orders.get_errors().form, "order_unconfirmed");
            assert_eq!(orders.get_quantity(), "1");
            assert_eq!(amount(&app, 0), is("3", "pza"));
            assert_eq!(orders.get_posted_quantity(), "");
            controller.shutdown();
        });
    }

    /// Two orders of a cake whose recipe takes 3 eggs: 2 cakes with 7 eggs on January 5, "Ana",
    /// and 1 cake with 3 on January 6, "Beto". Gives the eggs.
    async fn two_orders(client: &ApiClient) -> ProductDto {
        stock_eggs(client).await;
        let mut products = client.products().await.unwrap().products;
        let recipe = RecipeForm {
            product_id: Some(products[0].id),
            yield_quantity: "1".into(),
            notes: String::new(),
            lines: vec![RecipeLineForm {
                product_id: Some(products[1].id),
                quantity: "3".into(),
                unit: "pza".into(),
            }],
        };
        save_recipe(client, &recipe, &products).await.unwrap();
        for (date, made, eggs, memo) in [
            ("2026-01-05", "2", "7", "Ana"),
            ("2026-01-06", "1", "3", "Beto"),
        ] {
            let order = ProductionForm {
                date: date.into(),
                product_id: Some(products[0].id),
                quantity: made.into(),
                memo: memo.into(),
                inputs: vec![ProductionInputForm {
                    product_id: Some(products[1].id),
                    quantity: eggs.into(),
                    ..ProductionInputForm::default()
                }],
                corrected: false,
            };
            post_production(client, &order).await.unwrap();
        }
        products.remove(1)
    }

    fn open(app: &AppWindow, screen: &str) {
        app.set_current_screen(screen.into());
        app.invoke_navigate(screen.into());
    }

    /// Opens Operations, shows the operation with `memo` and presses "Correct".
    fn ask_to_correct(app: &AppWindow, memo: &'static str) {
        let row_of = move |app: &AppWindow| {
            let rows = app.global::<Operations>().get_rows();
            rows.iter()
                .position(|cells| cells.row_data(4).is_some_and(|cell| cell.text == memo))
        };
        open(app, "operations");
        wait_until(app, move |app| row_of(app).is_some());
        let operations = app.global::<Operations>();
        operations.invoke_select_row(row_of(app).unwrap() as i32);
        wait_until(app, move |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_memo() == memo
        });
        operations.invoke_ask("correct".into());
    }

    #[test]
    fn corrected_order_is_kept_until_recorded_cleared_or_signed_out() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            let client = controller.client().unwrap();
            let egg = controller.bridge.block_on(two_orders(&client));
            let orders = app.global::<Orders>();
            let operations = app.global::<Operations>();

            // An order being typed is not replaced: the corrected one waits for it.
            open(&app, "production");
            wait_until(&app, |app| app.global::<Recipes>().get_loaded());
            orders.set_memo("Otra".into());
            ask_to_correct(&app, "Ana");
            operations.invoke_confirm();
            wait_until(&app, |app| {
                app.get_current_screen() == "production"
                    && app.global::<Orders>().get_correction_waiting()
            });
            assert_eq!(orders.get_memo(), "Otra");
            assert_eq!(controller.pending_correction(), Some(Screen::Production));
            orders.invoke_clear();
            // Already gone while the products load, which can fail.
            assert!(!orders.get_correction_waiting());
            wait_until(&app, |app| app.global::<Orders>().get_memo() == "Ana");
            assert!(!orders.get_correction_waiting());
            assert_eq!(orders.get_date(), "2026-01-05");
            assert_eq!(orders.get_quantity(), "2");
            assert_eq!(amount(&app, 0), is("7", "pza"));
            assert_eq!(orders.get_lines().row_data(0).unwrap().variance, "+1 pza");

            // What was used stays, even once it is what the recipe asks for.
            cakes(&app, "1");
            assert_eq!(amount(&app, 0), is("7", "pza"));
            let mut line = orders.get_lines().row_data(0).unwrap();
            line.quantity = "3".into();
            orders.get_lines().set_row_data(0, line);
            orders.invoke_line_edited(0);
            cakes(&app, "2");
            assert_eq!(amount(&app, 0), is("3", "pza"));

            orders.set_product_index(0);
            orders.invoke_choose_product();
            assert_eq!(amount(&app, 0), is("3", "pza"));
            orders.set_product_index(1);
            orders.invoke_choose_product();

            // It survives the other tab and other screens, and blocks another correction.
            orders.set_showing_recipes(true);
            open(&app, "sales");
            ask_to_correct(&app, "Beto");
            assert_eq!(operations.get_pending_correction(), "production");
            assert_eq!(operations.get_confirming(), "");
            operations.invoke_open_pending();
            assert_eq!(app.get_current_screen(), "production");
            assert!(!orders.get_showing_recipes());
            assert_eq!(amount(&app, 0), is("3", "pza"));

            orders.invoke_post();
            assert!(app.get_busy());
            open(&app, "sales");
            wait_until(&app, |app| !app.get_busy());
            assert_eq!(controller.pending_correction(), None);
            open(&app, "production");
            assert_eq!(orders.get_memo(), "");
            let recorded = controller.bridge.block_on(latest_orders(&client)).unwrap();
            let status = |status: &str| {
                let with = |order: &&OperationDto| order.status.key() == status;
                recorded.iter().filter(with).count()
            };
            assert_eq!((status("active"), status("cancelled")), (2, 1));

            // An ingredient deactivated since then is marked on its line.
            let inactive = ProductForm {
                active: false,
                ..ProductForm::from_dto(&egg)
            };
            controller
                .bridge
                .block_on(update_product(&client, &egg, &inactive))
                .unwrap();
            ask_to_correct(&app, "Beto");
            operations.invoke_confirm();
            wait_until(&app, |app| app.global::<Orders>().get_memo() == "Beto");
            assert_eq!(amount(&app, 0), is("3", "pza"));
            let line = orders.get_lines().row_data(0).unwrap();
            assert_eq!(line.product_error, "inactive_product");
            controller.end_session();
            assert_eq!(controller.pending_correction(), None);
            assert_eq!(orders.get_memo(), "");
            controller.shutdown();
        });
    }
}
