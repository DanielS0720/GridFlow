//! The production screen: the products and recipes both of its tabs use, and the recipes tab,
//! which says what each finished good is made of and how much that yields (spec §7.6). The orders
//! tab is in `controller::production_orders`. The form checks what the API would refuse before
//! anything is sent, so the message lands on the ingredient it is about.

use std::collections::HashSet;

use gridflow_api::ops::recipe::MAX_INPUTS;
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::recipes::{
    PutRecipeRequest, RecipeDto, RecipeLineRequest, RecipesResponse,
};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{CoreError, Quantity, Unit, convert_quantity, normalize_unit};
use gridflow_store::ProductKind;
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem};
use uuid::Uuid;

use super::catalogs::{copy, format_quantity};
use super::documents::{
    PostError, id_at, index_of, left_behind, line_key, list_key, model, on_form_line,
    parse_quantity, single_line_field,
};
use super::my_account::local_time;
use super::startup::FormErrors;
use super::{Controller, Screen, UiError, resolve_error};
use crate::{AppWindow, Messages, Orders, RecipeErrors, RecipeLine, Recipes};

/// An ingredient of the recipe form, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipeLineForm {
    pub product_id: Option<Uuid>,
    pub quantity: String,
    /// The unit `quantity` is in; blank is the ingredient's own.
    pub unit: String,
}

impl RecipeLineForm {
    /// The user picked `product` for the line, which keeps its quantity only in the unit it was
    /// written in.
    pub fn pick(&mut self, product: Option<&ProductDto>) {
        self.product_id = product.map(|product| product.id);
        keep_amount(product, &mut self.quantity, &mut self.unit);
    }

    /// Neither a product nor a quantity: the line is left out of the recipe.
    fn is_blank(&self) -> bool {
        self.product_id.is_none() && self.quantity.trim().is_empty()
    }
}

/// The recipe of a finished good, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipeForm {
    /// The finished good the recipe makes.
    pub product_id: Option<Uuid>,
    /// How much the ingredients make, in the product's own unit.
    pub yield_quantity: String,
    pub notes: String,
    pub lines: Vec<RecipeLineForm>,
}

impl RecipeForm {
    /// The form filled in with `recipe`, to change it.
    pub fn from_dto(recipe: &RecipeDto) -> RecipeForm {
        RecipeForm {
            product_id: Some(recipe.product_id),
            yield_quantity: recipe.yield_quantity.to_string(),
            notes: recipe.notes.clone(),
            lines: recipe
                .lines
                .iter()
                .map(|line| RecipeLineForm {
                    product_id: Some(line.product_id),
                    quantity: line.quantity.to_string(),
                    unit: line.unit.clone(),
                })
                .collect(),
        }
    }

    /// The lines that are sent, each with its index in the form.
    fn sent(&self) -> impl Iterator<Item = (usize, &RecipeLineForm)> {
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.is_blank())
    }

    /// The product the recipe makes and the request that saves it, or the fields to fix:
    /// `product`, `yield_quantity`, `notes`, `lines`, and `lines[i].product`,
    /// `lines[i].quantity` and `lines[i].unit`, where `i` counts the blank lines too.
    pub fn to_request(
        &self,
        products: &[ProductDto],
    ) -> Result<(Uuid, PutRecipeRequest), FormErrors> {
        let mut errors = FormErrors::default();
        let output = active_product(&mut errors, "product".to_owned(), self.product_id, products);
        let yield_quantity = parse_quantity(&self.yield_quantity)
            .map_err(|code| errors.add("yield_quantity", code))
            .ok();
        if let (Some(output), Some(quantity)) = (output, yield_quantity)
            && Unit::parse(&output.unit) == Some(Unit::Piece)
            && !quantity.is_whole()
        {
            errors.add("yield_quantity", "whole_pieces");
        }
        let notes = single_line_field(&mut errors, "notes", &self.notes);
        match self.sent().count() {
            0 => errors.add("lines", "nothing_entered"),
            count if count > MAX_INPUTS => errors.add("lines", "too_many_inputs"),
            _ => {}
        }
        let mut seen = HashSet::new();
        let mut lines = Vec::new();
        for (index, line) in self.sent() {
            if let Some(line) = line_request(
                &mut errors,
                index,
                line,
                self.product_id,
                products,
                &mut seen,
            ) {
                lines.push(line);
            }
        }
        match (output, yield_quantity) {
            (Some(output), Some(yield_quantity)) if errors.is_empty() => Ok((
                output.id,
                PutRecipeRequest {
                    yield_quantity,
                    notes,
                    lines,
                },
            )),
            _ => Err(errors),
        }
    }
}

/// The active product `id` names in `products`, or its error under `key`.
pub(super) fn active_product<'a>(
    errors: &mut FormErrors,
    key: String,
    id: Option<Uuid>,
    products: &'a [ProductDto],
) -> Option<&'a ProductDto> {
    let Some(id) = id else {
        errors.add(key, "required");
        return None;
    };
    match products.iter().find(|product| product.id == id) {
        Some(product) if product.active => Some(product),
        Some(_) => {
            errors.add(key, "inactive_product");
            None
        }
        None => {
            errors.add(key, "unknown_product");
            None
        }
    }
}

/// Line `index` of the form as it is sent, or its errors. `output` is the product the recipe
/// makes and `seen` the ingredients of the lines before it.
fn line_request(
    errors: &mut FormErrors,
    index: usize,
    line: &RecipeLineForm,
    output: Option<Uuid>,
    products: &[ProductDto],
    seen: &mut HashSet<Uuid>,
) -> Option<RecipeLineRequest> {
    let key = line_key(index, "product");
    let product = active_product(errors, key.clone(), line.product_id, products);
    if let Some(id) = line.product_id {
        if Some(id) == output {
            errors.add(key, "own_input");
        } else if !seen.insert(id) {
            errors.add(key, "repeated_input");
        }
    }
    let quantity = parse_quantity(&line.quantity)
        .map_err(|code| errors.add(line_key(index, "quantity"), code))
        .ok()?;
    let product = product?;
    let unit = check_unit(errors, "lines", index, quantity, &line.unit, product)?;
    Some(RecipeLineRequest {
        product_id: product.id,
        quantity,
        unit: Some(unit.to_owned()),
    })
}

/// The unit `quantity` of `product` is written in (`unit`, or the product's own when blank), if
/// it converts exactly into the product's own; otherwise its error, on line `index` of `list`.
pub(super) fn check_unit<'a>(
    errors: &mut FormErrors,
    list: &str,
    index: usize,
    quantity: Quantity,
    unit: &'a str,
    product: &'a ProductDto,
) -> Option<&'a str> {
    let unit = match unit.trim() {
        "" => product.unit.as_str(),
        unit => unit,
    };
    let (field, code) = match convert_quantity(quantity, unit, &product.unit) {
        Ok(_) => return Some(unit),
        Err(CoreError::InexactConversion) => ("unit", "inexact_unit"),
        Err(CoreError::Overflow) => ("quantity", "too_large"),
        Err(_) => ("unit", "incompatible_unit"),
    };
    errors.add(list_key(list, index, field), code);
    None
}

/// A finished good that can be made: serial-tracked ones cannot (owner decision D10-A).
fn can_be_made(product: &ProductDto) -> bool {
    product.kind == ProductKind::FinishedGood && !product.serial_tracked
}

/// What a recipe can use (owner decision D5-A): raw materials and other finished goods, without
/// serial numbers.
fn can_be_used(product: &ProductDto) -> bool {
    matches!(
        product.kind,
        ProductKind::RawMaterial | ProductKind::FinishedGood
    ) && !product.serial_tracked
}

/// The products a recipe can make, and `keep`, the one on the form, even if it is inactive.
pub fn recipe_outputs(products: &[ProductDto], keep: Option<Uuid>) -> Vec<&ProductDto> {
    products
        .iter()
        .filter(|product| (product.active && can_be_made(product)) || Some(product.id) == keep)
        .collect()
}

/// The products a recipe can use, and `keep`, the ones on the form, even if they are inactive.
pub fn recipe_inputs<'a>(products: &'a [ProductDto], keep: &[Uuid]) -> Vec<&'a ProductDto> {
    products
        .iter()
        .filter(|product| (product.active && can_be_used(product)) || keep.contains(&product.id))
        .collect()
}

/// The units a quantity of a product kept in `unit` can be written in: every one of its
/// dimension, or only its own text when it is not a known unit.
pub fn unit_options(unit: &str) -> Vec<String> {
    match Unit::parse(unit) {
        Some(known) => Unit::ALL
            .iter()
            .filter(|option| option.dimension() == known.dimension())
            .map(|option| option.symbol().to_owned())
            .collect(),
        None => vec![normalize_unit(unit)],
    }
}

/// A line gets `product`: it keeps its `unit` if `product` can be written in it. Otherwise it
/// takes the product's own unit, and a quantity written in another one goes away, because the
/// number alone would mean something else.
pub(super) fn keep_amount(product: Option<&ProductDto>, quantity: &mut String, unit: &mut String) {
    let offered = product.map(|product| unit_options(&product.unit));
    if offered.is_some_and(|units| units.contains(&normalize_unit(unit))) {
        return;
    }
    if !unit.trim().is_empty() {
        quantity.clear();
    }
    *unit = product
        .map(|product| normalize_unit(&product.unit))
        .unwrap_or_default();
}

/// What the business has to add before it can write a recipe, which takes a finished good and
/// another product to make it of: `finished_good`, `ingredient`, `both`, or empty when nothing
/// is missing.
pub fn missing_products(products: &[ProductDto]) -> &'static str {
    // Whatever can be made can also be used, but not in its own recipe.
    match (
        recipe_outputs(products, None).len(),
        recipe_inputs(products, &[]).len(),
    ) {
        (0, 0) => "both",
        (0, _) => "finished_good",
        (_, 1) => "ingredient",
        _ => "",
    }
}

/// A recipe in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeRow {
    pub product_id: Uuid,
    pub name: String,
    /// What the recipe makes, such as `2 pza`.
    pub yields: String,
    /// How many ingredients it has.
    pub lines: usize,
    /// When it was last saved, in this computer's time zone.
    pub updated_at: String,
}

/// The recipes for the list, in the API's order (by product name).
pub fn recipe_rows(response: &RecipesResponse) -> Vec<RecipeRow> {
    response
        .recipes
        .iter()
        .map(|recipe| RecipeRow {
            product_id: recipe.product_id,
            name: recipe.name.clone(),
            yields: format!("{} {}", format_quantity(recipe.yield_quantity), recipe.unit),
            lines: recipe.lines.len(),
            updated_at: local_time(recipe.updated_at),
        })
        .collect()
}

/// Puts `saved` among `recipes`: in the place of the recipe its product had, or where its name
/// goes. The next load brings the API's own order.
pub fn keep_saved(recipes: &mut Vec<RecipeDto>, saved: RecipeDto) {
    if let Some(recipe) = recipes
        .iter_mut()
        .find(|recipe| recipe.product_id == saved.product_id)
    {
        *recipe = saved;
        return;
    }
    let name = saved.name.to_lowercase();
    let place = recipes
        .iter()
        .position(|recipe| recipe.name.to_lowercase() > name)
        .unwrap_or(recipes.len());
    recipes.insert(place, saved);
}

/// Checks and saves `form` as the first recipe of its product. When the server already has one,
/// nothing is saved: the `PUT` would replace it without a word. A recipe another user saves
/// between the question and the `PUT` is still replaced; the API has no way to refuse that.
pub async fn create_recipe(
    client: &ApiClient,
    form: &RecipeForm,
    products: &[ProductDto],
) -> Result<RecipeDto, PostError> {
    let (product_id, _) = form.to_request(products).map_err(PostError::Invalid)?;
    let existing = client.recipe(product_id).await.map_err(PostError::Failed)?;
    if existing.is_some() {
        let mut errors = FormErrors::default();
        errors.add("product", "recipe_exists");
        return Err(PostError::Invalid(errors));
    }
    save_recipe(client, form, products).await
}

/// Checks and saves `form`, replacing any recipe its product has.
pub async fn save_recipe(
    client: &ApiClient,
    form: &RecipeForm,
    products: &[ProductDto],
) -> Result<RecipeDto, PostError> {
    let (product_id, request) = form.to_request(products).map_err(PostError::Invalid)?;
    client
        .put_recipe(product_id, &request)
        .await
        .map(|response| response.recipe)
        .map_err(|error| recipe_refusal(on_form_line(error, form.sent().map(|(index, _)| index))))
}

/// A refusal of the API shown on the form, and on the line it names. The form checks the same
/// rules first, so this is what changed on the server since the products were loaded.
fn recipe_refusal(error: ClientError) -> PostError {
    let ClientError::Api {
        status: 422,
        code,
        message,
        details,
    } = &error
    else {
        return PostError::Failed(error);
    };
    let mut errors = FormErrors::default();
    if let Some(details) = details {
        errors.add(line_key(details.line, "product"), "line_refused");
    }
    errors.add("form", code);
    errors.add("form_detail", message);
    PostError::Invalid(errors)
}

/// Deletes the recipe of a product. The product and the orders already recorded stay.
pub async fn remove_recipe(client: &ApiClient, product_id: Uuid) -> Result<(), ClientError> {
    client.delete_recipe(product_id).await
}

/// What the production screen loaded, and how the drop-downs of its recipes map to ids.
#[derive(Debug, Default)]
pub(super) struct ProductionData {
    /// The screen was opened in this session.
    shown: bool,
    pub(super) products: Vec<ProductDto>,
    pub(super) recipes: Vec<RecipeDto>,
    /// The products behind the rows of the list, in order, and the highlighted one.
    recipe_ids: Vec<Uuid>,
    selected: Option<Uuid>,
    /// The ids behind the product drop-downs after their first entry ("Choose a product").
    output_ids: Vec<Uuid>,
    input_ids: Vec<Uuid>,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
}

/// The errors of the header and the message of the footer. Errors on fields only still show a
/// message there, because the field may be scrolled out of view.
fn recipe_errors(errors: &FormErrors) -> RecipeErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    RecipeErrors {
        product: get("product"),
        yield_quantity: get("yield_quantity"),
        notes: get("notes"),
        lines: get("lines"),
        form: match errors.get("form") {
            Some(code) => code.into(),
            None if errors.is_empty() => "".into(),
            None => "recipe_not_saved".into(),
        },
        form_detail: get("form_detail"),
    }
}

/// The name of `product` in a drop-down, marked when it is inactive.
pub(super) fn choice_name(product: &ProductDto, messages: &Messages<'_>) -> SharedString {
    if product.active {
        product.name.as_str().into()
    } else {
        messages.invoke_inactive_name(product.name.as_str().into())
    }
}

/// The units offered for `product` (none without one) and the index of `unit` among them, or of
/// the product's own unit when `unit` is not one of them.
pub(super) fn unit_choice(product: Option<&ProductDto>, unit: &str) -> (Vec<SharedString>, i32) {
    let Some(product) = product else {
        return (Vec::new(), 0);
    };
    let options = unit_options(&product.unit);
    let find = |unit: &str| {
        let unit = normalize_unit(unit);
        options.iter().position(|option| *option == unit)
    };
    let index = find(unit)
        .or_else(|| find(&product.unit))
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(0);
    (options.into_iter().map(SharedString::from).collect(), index)
}

/// The unit at `index` of the ones a line offers; empty before it has a product.
pub(super) fn unit_at(units: &ModelRc<SharedString>, index: i32) -> String {
    usize::try_from(index)
        .ok()
        .and_then(|index| units.row_data(index))
        .unwrap_or_default()
        .into()
}

/// Drops the highlighted row of the list.
fn clear_selection(recipes: &Recipes<'_>) {
    recipes.set_row_selected(false);
    recipes.set_selected_name("".into());
    recipes.set_confirming_delete(false);
    recipes.set_selection_epoch(recipes.get_selection_epoch().wrapping_add(1));
}

impl Controller {
    pub(super) fn wire_production(&self, app: &AppWindow) {
        let recipes = app.global::<Recipes>();
        let this = self.clone();
        recipes.on_new_recipe(move || this.new_recipe());
        let this = self.clone();
        recipes.on_select(move |row| this.select_recipe(row));
        let this = self.clone();
        recipes.on_open_recipe(move || this.open_recipe());
        let this = self.clone();
        recipes.on_choose_product(move || this.choose_recipe_product());
        let this = self.clone();
        recipes.on_choose_input(move |row| this.choose_recipe_input(row));
        let this = self.clone();
        recipes.on_line_edited(move |row| this.recipe_line_edited(row));
        let this = self.clone();
        recipes.on_add_line(move || this.add_recipe_line());
        let this = self.clone();
        recipes.on_remove_line(move |row| this.remove_recipe_line(row));
        let this = self.clone();
        recipes.on_close_form(move || {
            this.with_window(|app| this.close_recipe_form(app));
        });
        let this = self.clone();
        recipes.on_save(move || this.save_recipe_form());
        let this = self.clone();
        recipes.on_delete(move || this.delete_selected_recipe());
        self.wire_orders(app);
    }

    /// The shell opened the screen `key`: the production screen loads its products, its recipes
    /// and the latest orders. Coming back keeps the order and the recipe being typed.
    pub(super) fn open_production(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Production) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().production.shown, true);
        if first {
            self.with_window(|app| self.new_order(app));
        }
        self.load_production();
        self.load_orders();
    }

    pub(super) fn load_production(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.production.generation += 1;
            inner.production.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                tokio::try_join!(client.products(), client.recipes()).map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().production.generation != generation {
                    return;
                }
                match result {
                    Ok((products, recipes)) => {
                        {
                            let mut inner = this.lock();
                            inner.production.products = products.products;
                            inner.production.recipes = recipes.recipes;
                        }
                        this.with_window(|app| {
                            app.global::<Recipes>().set_loaded(true);
                            this.render_production(app);
                            this.place_corrected_order(app);
                        });
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Another screen opened: loads still running are dropped.
    pub(super) fn leave_production(&self) {
        self.lock().production.generation += 1;
        self.leave_orders();
        self.with_window(|app| app.global::<Recipes>().set_confirming_delete(false));
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_production(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let generation = inner.production.generation + 1;
            inner.production = ProductionData {
                generation,
                ..ProductionData::default()
            };
        }
        let recipes = app.global::<Recipes>();
        recipes.set_loaded(false);
        recipes.set_missing("".into());
        recipes.set_rows(ModelRc::default());
        recipes.set_form_open(false);
        recipes.set_notes("".into());
        recipes.set_yield_quantity("".into());
        recipes.set_lines(ModelRc::default());
        recipes.set_product_names(ModelRc::default());
        recipes.set_input_names(ModelRc::default());
        recipes.set_errors(RecipeErrors::default());
        clear_selection(&recipes);
        self.reset_orders(app);
    }

    /// Puts the loaded recipes on screen, with none highlighted, and the drop-downs of both forms
    /// in the current language, keeping what they point at by id.
    pub(super) fn render_production(&self, app: &AppWindow) {
        let recipes = app.global::<Recipes>();
        let form = recipes.get_form_open().then(|| self.read_recipe(app));
        let (rows, missing) = {
            let mut inner = self.lock();
            let data = &mut inner.production;
            if !data.shown {
                return;
            }
            let response = RecipesResponse {
                recipes: std::mem::take(&mut data.recipes),
            };
            let rows = recipe_rows(&response);
            data.recipes = response.recipes;
            data.recipe_ids = rows.iter().map(|row| row.product_id).collect();
            data.selected = None;
            (rows, missing_products(&data.products))
        };
        let cells = |row: RecipeRow| {
            model(
                [row.name, row.yields, row.lines.to_string(), row.updated_at]
                    .into_iter()
                    .map(|cell| StandardListViewItem::from(SharedString::from(cell)))
                    .collect(),
            )
        };
        recipes.set_rows(model(rows.into_iter().map(cells).collect()));
        recipes.set_missing(missing.into());
        clear_selection(&recipes);
        if let Some(form) = form {
            self.show_recipe_choices(app, &form);
        }
        self.render_orders(app);
    }

    /// Fills the drop-downs of the form with what `form` can choose and points them at what it
    /// chose. The rows of the form are the lines of `form`.
    fn show_recipe_choices(&self, app: &AppWindow, form: &RecipeForm) {
        let messages = app.global::<Messages>();
        let recipes = app.global::<Recipes>();
        let used: Vec<Uuid> = form
            .lines
            .iter()
            .filter_map(|line| line.product_id)
            .collect();
        let first = messages.invoke_label_text("choose_product".into());
        let mut inner = self.lock();
        let data = &mut inner.production;
        let outputs = recipe_outputs(&data.products, form.product_id);
        let inputs = recipe_inputs(&data.products, &used);
        let names = |products: &[&ProductDto]| -> Vec<SharedString> {
            std::iter::once(first.clone())
                .chain(
                    products
                        .iter()
                        .map(|product| choice_name(product, &messages)),
                )
                .collect()
        };
        let (output_names, input_names) = (names(&outputs), names(&inputs));
        let find = |id: Option<Uuid>| data.products.iter().find(|product| Some(product.id) == id);
        let yield_unit: SharedString = find(form.product_id)
            .map(|product| product.unit.as_str())
            .unwrap_or_default()
            .into();
        let units: Vec<_> = form
            .lines
            .iter()
            .map(|line| unit_choice(find(line.product_id), &line.unit))
            .collect();
        let output_ids: Vec<Uuid> = outputs.iter().map(|product| product.id).collect();
        let input_ids: Vec<Uuid> = inputs.iter().map(|product| product.id).collect();
        let product_index = index_of(&output_ids, form.product_id, 1);
        let input_indices: Vec<i32> = form
            .lines
            .iter()
            .map(|line| index_of(&input_ids, line.product_id, 1))
            .collect();
        data.output_ids = output_ids;
        data.input_ids = input_ids;
        drop(inner);

        recipes.set_product_names(model(output_names));
        recipes.set_product_index(product_index);
        recipes.set_yield_unit(yield_unit);
        recipes.set_input_names(model(input_names));
        let lines = recipes.get_lines();
        for (row, (index, (units, unit_index))) in input_indices.into_iter().zip(units).enumerate()
        {
            if let Some(mut line) = lines.row_data(row) {
                line.product_index = index;
                line.units = model(units);
                line.unit_index = unit_index;
                lines.set_row_data(row, line);
            }
        }
    }

    /// Opens the form on `form`: a new recipe, or (`editing`) the one its product has.
    fn put_recipe(&self, app: &AppWindow, form: &RecipeForm, editing: bool) {
        let recipes = app.global::<Recipes>();
        recipes.set_editing(editing);
        recipes.set_yield_quantity(form.yield_quantity.as_str().into());
        recipes.set_notes(form.notes.as_str().into());
        recipes.set_lines(model(
            form.lines
                .iter()
                .map(|line| RecipeLine {
                    quantity: line.quantity.as_str().into(),
                    ..RecipeLine::default()
                })
                .collect(),
        ));
        self.show_recipe_choices(app, form);
        recipes.set_errors(RecipeErrors::default());
        recipes.set_confirming_delete(false);
        recipes.set_form_open(true);
    }

    /// The form on screen.
    fn read_recipe(&self, app: &AppWindow) -> RecipeForm {
        let recipes = app.global::<Recipes>();
        let inner = self.lock();
        let data = &inner.production;
        RecipeForm {
            product_id: id_at(&data.output_ids, recipes.get_product_index(), 1),
            yield_quantity: recipes.get_yield_quantity().into(),
            notes: recipes.get_notes().into(),
            lines: recipes
                .get_lines()
                .iter()
                .map(|line| RecipeLineForm {
                    product_id: id_at(&data.input_ids, line.product_index, 1),
                    unit: unit_at(&line.units, line.unit_index),
                    quantity: line.quantity.into(),
                })
                .collect(),
        }
    }

    /// Whether a recipe is open to change it or has something typed.
    pub(super) fn recipe_typed(&self, app: &AppWindow) -> bool {
        let recipes = app.global::<Recipes>();
        if !recipes.get_form_open() {
            return false;
        }
        let form = self.read_recipe(app);
        recipes.get_editing()
            || form.product_id.is_some()
            || !form.yield_quantity.trim().is_empty()
            || !form.notes.trim().is_empty()
            || form.lines.iter().any(|line| !line.is_blank())
    }

    /// Goes back to the list, which opens with no row highlighted.
    fn close_recipe_form(&self, app: &AppWindow) {
        self.lock().production.selected = None;
        let recipes = app.global::<Recipes>();
        recipes.set_form_open(false);
        clear_selection(&recipes);
    }

    fn new_recipe(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let form = RecipeForm {
            lines: vec![RecipeLineForm::default()],
            ..RecipeForm::default()
        };
        self.put_recipe(&app, &form, false);
    }

    /// Opens the recipes tab on a new recipe of `product_id`, or on the recipe already being
    /// typed there, which is not lost.
    pub(super) fn start_recipe_for(&self, product_id: Option<Uuid>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        app.global::<Orders>().set_showing_recipes(true);
        if app.global::<Recipes>().get_form_open() {
            return;
        }
        let form = RecipeForm {
            product_id,
            lines: vec![RecipeLineForm::default()],
            ..RecipeForm::default()
        };
        self.put_recipe(&app, &form, false);
    }

    /// The user highlighted row `row` of the list (`-1`: none).
    fn select_recipe(&self, row: i32) {
        let name = {
            let mut inner = self.lock();
            let data = &mut inner.production;
            data.selected = id_at(&data.recipe_ids, row, 0);
            data.recipes
                .iter()
                .find(|recipe| Some(recipe.product_id) == data.selected)
                .map(|recipe| SharedString::from(recipe.name.as_str()))
        };
        self.with_window(|app| {
            let recipes = app.global::<Recipes>();
            recipes.set_row_selected(name.is_some());
            recipes.set_selected_name(name.unwrap_or_default());
            recipes.set_confirming_delete(false);
        });
    }

    /// Opens the highlighted recipe; a viewer reads it without changing it.
    fn open_recipe(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() {
            return;
        }
        let form = {
            let inner = self.lock();
            let data = &inner.production;
            data.recipes
                .iter()
                .find(|recipe| Some(recipe.product_id) == data.selected)
                .map(RecipeForm::from_dto)
        };
        if let Some(form) = form {
            self.put_recipe(&app, &form, true);
        }
    }

    /// The user picked the product the recipe makes: its unit is the one of the yield.
    fn choose_recipe_product(&self) {
        self.with_window(|app| {
            let form = self.read_recipe(app);
            let unit = {
                let inner = self.lock();
                let products = &inner.production.products;
                products
                    .iter()
                    .find(|product| Some(product.id) == form.product_id)
                    .map(|product| SharedString::from(product.unit.as_str()))
            };
            let recipes = app.global::<Recipes>();
            recipes.set_yield_unit(unit.unwrap_or_default());
            let mut errors = recipes.get_errors();
            errors.product = "".into();
            recipes.set_errors(errors);
        });
    }

    /// The user picked the ingredient of line `row`: the line offers its units, and keeps its
    /// amount if it can be written in them.
    fn choose_recipe_input(&self, row: i32) {
        self.change_recipe_line(row, |this, line| {
            let inner = this.lock();
            let data = &inner.production;
            let id = id_at(&data.input_ids, line.product_index, 1);
            let product = data.products.iter().find(|product| Some(product.id) == id);
            let mut form = RecipeLineForm {
                product_id: None,
                quantity: line.quantity.as_str().into(),
                unit: unit_at(&line.units, line.unit_index),
            };
            form.pick(product);
            let (units, index) = unit_choice(product, &form.unit);
            line.quantity = form.quantity.into();
            line.units = model(units);
            line.unit_index = index;
        });
    }

    fn recipe_line_edited(&self, row: i32) {
        self.change_recipe_line(row, |_, _| {});
    }

    /// Applies `change` to line `row`, which loses its errors.
    fn change_recipe_line(&self, row: i32, change: impl FnOnce(&Controller, &mut RecipeLine)) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Recipes>().get_lines();
        let Some((row, mut line)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, lines.row_data(row)?)))
        else {
            return;
        };
        change(self, &mut line);
        line.product_error = "".into();
        line.quantity_error = "".into();
        line.unit_error = "".into();
        lines.set_row_data(row, line);
    }

    fn add_recipe_line(&self) {
        self.with_window(|app| {
            let recipes = app.global::<Recipes>();
            let mut lines: Vec<RecipeLine> = recipes.get_lines().iter().collect();
            if lines.len() < MAX_INPUTS {
                lines.push(RecipeLine::default());
                recipes.set_lines(model(lines));
            }
        });
    }

    fn remove_recipe_line(&self, row: i32) {
        self.with_window(|app| {
            let recipes = app.global::<Recipes>();
            let mut lines: Vec<RecipeLine> = recipes.get_lines().iter().collect();
            let Some(row) = usize::try_from(row).ok().filter(|row| *row < lines.len()) else {
                return;
            };
            lines.remove(row);
            if lines.is_empty() {
                lines.push(RecipeLine::default());
            }
            recipes.set_lines(model(lines));
        });
    }

    fn show_recipe_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let recipes = app.global::<Recipes>();
        recipes.set_errors(recipe_errors(errors));
        let lines = recipes.get_lines();
        for row in 0..lines.row_count() {
            let Some(mut line) = lines.row_data(row) else {
                continue;
            };
            let get = |field: &str| errors.get(&line_key(row, field)).unwrap_or_default();
            line.product_error = get("product").into();
            line.quantity_error = get("quantity").into();
            line.unit_error = get("unit").into();
            lines.set_row_data(row, line);
        }
    }

    /// Saves the recipe on the form. `busy` is set before anything is sent and checked first, so
    /// a second click sends nothing. Once saved, the form closes and the list shows what the
    /// server saved at once, so the recipe never opens with its old values, whatever becomes of
    /// the reload that follows. The list is also reloaded after a refusal of the server, which
    /// knows something the app does not, and after a failure, which may have come after the save.
    fn save_recipe_form(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let recipes = app.global::<Recipes>();
        if app.get_busy() || !app.get_can_write() || !recipes.get_form_open() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let form = self.read_recipe(&app);
        let editing = recipes.get_editing();
        let products: Vec<ProductDto> = self
            .lock()
            .production
            .products
            .iter()
            .filter_map(copy)
            .collect();
        self.show_recipe_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let saved = if editing {
                    save_recipe(&client, &form, &products).await
                } else {
                    create_recipe(&client, &form, &products).await
                };
                match saved {
                    Ok(recipe) => Ok(recipe),
                    Err(PostError::Invalid(errors)) => Err(Err(errors)),
                    Err(PostError::Failed(error)) => Err(Ok(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))),
                }
            },
            move |result: Result<RecipeDto, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                match result {
                    Ok(recipe) => {
                        keep_saved(&mut this.lock().production.recipes, recipe);
                        this.close_recipe_form(&app);
                        this.render_production(&app);
                        this.open_production(&app.get_current_screen());
                    }
                    Err(Err(errors)) => {
                        this.show_recipe_errors(&app, &errors);
                        if app.get_current_screen() != Screen::Production.key() {
                            this.fail(left_behind(&errors, Some(Screen::Production)));
                        } else if errors.get("form").is_some()
                            || errors.get("product") == Some("recipe_exists")
                        {
                            this.load_production();
                        }
                    }
                    Err(Ok(error)) => {
                        this.fail(error);
                        this.open_production(&app.get_current_screen());
                    }
                }
            },
        );
    }

    /// Deletes the highlighted recipe, once the user confirmed it: it leaves the list at once.
    /// The list is reloaded even after a failure: another user may have deleted it first.
    fn delete_selected_recipe(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(product_id) = self.lock().production.selected else {
            return;
        };
        app.global::<Recipes>().set_confirming_delete(false);
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                remove_recipe(&client, product_id).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| {
                    app.set_busy(false);
                    if result.is_ok() {
                        this.lock()
                            .production
                            .recipes
                            .retain(|recipe| recipe.product_id != product_id);
                        this.render_production(app);
                    }
                    this.open_production(&app.get_current_screen());
                });
                if let Err(error) = result {
                    this.fail(error);
                }
            },
        );
    }
}
