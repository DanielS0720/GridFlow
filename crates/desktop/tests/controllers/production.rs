use gridflow_api::ops::adjustment::{AdjustmentDirection, AdjustmentKind};
use gridflow_api::ops::cancel::CancelRequest;
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::recipes::{RecipeDto, RecipeLineDto};
use gridflow_api::routes::users::CreateUserRequest;
use gridflow_client::{ApiClient, ClientError, parse_server_url};
use gridflow_core::{Currency, Quantity, convert_quantity};
use gridflow_desktop::controller::assets::{AdjustmentForm, AdjustmentLineForm, post_adjustment};
use gridflow_desktop::controller::catalogs::{ProductForm, create_product, update_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, PostError, RECENT_LIMIT,
    TaxChoice, may_be_recorded, post_document,
};
use gridflow_desktop::controller::my_account::local_time;
use gridflow_desktop::controller::production::{
    RecipeForm, RecipeLineForm, create_recipe, keep_saved, missing_products, recipe_inputs,
    recipe_outputs, recipe_rows, remove_recipe, save_recipe, unit_options,
};
use gridflow_desktop::controller::production_orders::{
    ProductionForm, ProductionInputForm, keep_posted, latest_orders, listed_order, order_rows,
    post_production, unit_cost,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::controller::{Screen, can_write, screens_for};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{ProductKind, Role};
use tempfile::TempDir;
use uuid::Uuid;

use crate::proxy::Proxy;

const CAKE: usize = 0;
const FLOUR: usize = 1;
const SUGAR: usize = 2;
const EGG: usize = 3;
const BUTTER: usize = 4;
const MILK: usize = 5;
const PANTRY: [(&str, ProductKind, &str); 6] = [
    ("Pastel de vainilla", ProductKind::FinishedGood, "pza"),
    ("Harina", ProductKind::RawMaterial, "kg"),
    ("Azúcar", ProductKind::RawMaterial, "kg"),
    ("Huevo", ProductKind::RawMaterial, "pza"),
    ("Mantequilla", ProductKind::RawMaterial, "g"),
    ("Leche", ProductKind::RawMaterial, "L"),
];

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
}

impl Books {
    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Pastelería Sol".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let client = setup(&client, &form).await.unwrap().client;
    for (name, kind, unit) in PANTRY {
        let form = ProductForm {
            name: name.into(),
            kind,
            unit: unit.into(),
            ..ProductForm::default()
        };
        create_product(&client, &form).await.unwrap();
    }
    Books {
        _dir: dir,
        backend,
        client,
    }
}

async fn products(client: &ApiClient) -> Vec<ProductDto> {
    client.products().await.unwrap().products
}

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

fn pantry() -> Vec<ProductDto> {
    PANTRY
        .into_iter()
        .map(|(name, kind, unit)| product(name, kind, unit))
        .collect()
}

fn line(product: &ProductDto, quantity: &str, unit: &str) -> RecipeLineForm {
    RecipeLineForm {
        product_id: Some(product.id),
        quantity: quantity.into(),
        unit: unit.into(),
    }
}

fn vanilla(products: &[ProductDto]) -> RecipeForm {
    RecipeForm {
        product_id: Some(products[CAKE].id),
        yield_quantity: "2".into(),
        notes: "  Hornear 40 min a 180 °C ".into(),
        lines: vec![
            line(&products[FLOUR], "500", "g"),
            line(&products[SUGAR], "400", "g"),
            line(&products[EGG], "6", "pza"),
            line(&products[BUTTER], "0.25", "kg"),
            line(&products[MILK], "250", "mL"),
        ],
    }
}

fn unreachable() -> ApiClient {
    ApiClient::new(parse_server_url("http://127.0.0.1:1").unwrap()).unwrap()
}

async fn invalid(client: &ApiClient, form: &RecipeForm, products: &[ProductDto]) -> FormErrors {
    match save_recipe(client, form, products).await {
        Err(PostError::Invalid(errors)) => errors,
        other => panic!("expected form errors, got {other:?}"),
    }
}

fn found(errors: &FormErrors) -> Vec<(&str, &str)> {
    errors
        .0
        .iter()
        .map(|(field, code)| (field.as_str(), code.as_str()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_and_edit_recipe() {
    let books = books().await;
    let client = &books.client;
    let products = products(client).await;
    let mut form = vanilla(&products);
    form.lines.insert(1, RecipeLineForm::default());

    let created: RecipeDto = create_recipe(client, &form, &products).await.unwrap();
    assert_eq!(created.notes, "Hornear 40 min a 180 °C");
    assert_eq!(created.lines.len(), 5);
    assert_eq!(created.lines[0].stock_quantity.to_string(), "0.5");
    assert_eq!(created.lines[3].stock_quantity.to_string(), "250");
    let mut again = form.clone();
    again.yield_quantity = "9".into();
    match create_recipe(client, &again, &products).await {
        Err(PostError::Invalid(errors)) => {
            assert_eq!(found(&errors), [("product", "recipe_exists")]);
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(
        recipe_rows(&client.recipes().await.unwrap())[0].yields,
        "2 pza"
    );

    let mut form = RecipeForm::from_dto(&created);
    assert_eq!(form.lines[3], line(&products[BUTTER], "0.25", "kg"));
    form.lines[3] = line(&products[BUTTER], "300", "g");
    let saved = save_recipe(client, &form, &products).await.unwrap();
    assert!(saved.updated_at > created.updated_at);

    let rows = recipe_rows(&client.recipes().await.unwrap());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].product_id, products[CAKE].id);
    assert_eq!(rows[0].name, "Pastel de vainilla");
    assert_eq!(rows[0].yields, "2 pza");
    assert_eq!(rows[0].lines, 5);
    assert_eq!(rows[0].updated_at, local_time(saved.updated_at));

    remove_recipe(client, products[CAKE].id).await.unwrap();
    assert!(client.recipes().await.unwrap().recipes.is_empty());
    books.close().await;
}

#[tokio::test]
async fn incompatible_unit_flagged_before_posting() {
    let products = pantry();
    let mut form = vanilla(&products);
    form.lines[2] = line(&products[EGG], "500", "g");
    let errors = invalid(&unreachable(), &form, &products).await;
    assert_eq!(found(&errors), [("lines[2].unit", "incompatible_unit")]);
}

#[tokio::test]
async fn inexact_unit_flagged_before_posting() {
    let products = pantry();
    let mut form = vanilla(&products);
    form.lines.insert(0, RecipeLineForm::default());
    form.lines[1] = line(&products[FLOUR], "2.5", "g");
    let errors = invalid(&unreachable(), &form, &products).await;
    assert_eq!(found(&errors), [("lines[1].unit", "inexact_unit")]);
}

#[tokio::test]
async fn recipe_rules_flagged_before_posting() {
    let products = pantry();
    let form = RecipeForm {
        product_id: None,
        yield_quantity: "0".into(),
        notes: "a\nb".into(),
        lines: vec![RecipeLineForm::default()],
    };
    let errors = invalid(&unreachable(), &form, &products).await;
    assert_eq!(
        found(&errors),
        [
            ("lines", "nothing_entered"),
            ("notes", "invalid_characters"),
            ("product", "required"),
            ("yield_quantity", "zero"),
        ]
    );

    let mut form = vanilla(&products);
    form.yield_quantity = "2.5".into();
    form.lines = vec![
        line(&products[CAKE], "1", "pza"),
        line(&products[FLOUR], "", "g"),
        line(&products[FLOUR], "1", "kg"),
        RecipeLineForm {
            quantity: "3".into(),
            ..RecipeLineForm::default()
        },
    ];
    let errors = invalid(&unreachable(), &form, &products).await;
    assert_eq!(
        found(&errors),
        [
            ("lines[0].product", "own_input"),
            ("lines[1].quantity", "required"),
            ("lines[2].product", "repeated_input"),
            ("lines[3].product", "required"),
            ("yield_quantity", "whole_pieces"),
        ]
    );

    form.lines = (0..101)
        .map(|_| line(&products[FLOUR], "1", "kg"))
        .collect();
    let errors = invalid(&unreachable(), &form, &products).await;
    assert_eq!(errors.get("lines"), Some("too_many_inputs"));
}

#[test]
fn pickers_offer_what_the_api_accepts() {
    let mut products = pantry();
    products.push(product("Caja revendida", ProductKind::Resale, "pza"));
    products.push(product("Decorado", ProductKind::Service, "hr"));
    products.push(product("Betún", ProductKind::FinishedGood, "charola"));
    products.push(product("Horno", ProductKind::FinishedGood, "pza"));
    products[9].serial_tracked = true;
    products[BUTTER].active = false;
    let names = |found: Vec<&ProductDto>| -> Vec<String> {
        found.iter().map(|product| product.name.clone()).collect()
    };
    assert_eq!(
        names(recipe_outputs(&products, None)),
        ["Pastel de vainilla", "Betún"]
    );
    assert_eq!(
        names(recipe_inputs(&products, &[])),
        [
            "Pastel de vainilla",
            "Harina",
            "Azúcar",
            "Huevo",
            "Leche",
            "Betún"
        ]
    );
    assert!(
        names(recipe_inputs(&products, &[products[BUTTER].id])).contains(&"Mantequilla".to_owned())
    );

    assert_eq!(unit_options("Kilos"), ["kg", "g"]);
    assert_eq!(unit_options("mL"), ["L", "mL"]);
    assert_eq!(unit_options("pza"), ["pza"]);
    assert_eq!(unit_options(" charola "), ["charola"]);

    assert_eq!(missing_products(&products), "");
    assert_eq!(missing_products(&products[..1]), "ingredient");
    let made = [
        product("Betún", ProductKind::FinishedGood, "kg"),
        product("Pastel", ProductKind::FinishedGood, "pza"),
    ];
    assert_eq!(missing_products(&made), "");
    assert_eq!(missing_products(&products[1..4]), "finished_good");
    assert_eq!(missing_products(&products[9..]), "both");
}

#[test]
fn ingredient_change_keeps_number_and_unit_together() {
    let products = pantry();
    let mut butter = line(&products[BUTTER], "1.25", "kg");
    butter.pick(Some(&products[BUTTER]));
    assert_eq!(butter, line(&products[BUTTER], "1.25", "kg"));
    butter.pick(Some(&products[FLOUR]));
    assert_eq!(butter, line(&products[FLOUR], "1.25", "kg"));
    butter.pick(Some(&products[EGG]));
    assert_eq!(butter, line(&products[EGG], "", "pza"));
    let mut none = line(&products[BUTTER], "1.25", "kg");
    none.pick(None);
    assert_eq!(none, RecipeLineForm::default());
    let mut typed_first = RecipeLineForm {
        quantity: "500".into(),
        ..RecipeLineForm::default()
    };
    typed_first.pick(Some(&products[BUTTER]));
    assert_eq!(typed_first, line(&products[BUTTER], "500", "g"));
}

#[test]
fn saved_recipe_takes_its_place_in_the_list() {
    let recipe = |id: u128, name: &str, quantity: i64| RecipeDto {
        product_id: Uuid::from_u128(id),
        name: name.into(),
        unit: "pza".into(),
        yield_quantity: Quantity::from_milli(quantity),
        notes: String::new(),
        lines: Vec::new(),
        updated_at: chrono::DateTime::UNIX_EPOCH,
        updated_by: Uuid::nil(),
    };
    let mut recipes = vec![recipe(1, "Betún", 1000), recipe(2, "Pastel", 1000)];
    keep_saved(&mut recipes, recipe(1, "Betún", 2000));
    keep_saved(&mut recipes, recipe(3, "galleta", 3000));
    keep_saved(&mut recipes, recipe(4, "Rosca", 4000));
    let listed: Vec<(&str, i64)> = recipes
        .iter()
        .map(|recipe| (recipe.name.as_str(), recipe.yield_quantity.milli()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Betún", 2000),
            ("galleta", 3000),
            ("Pastel", 1000),
            ("Rosca", 4000)
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deactivated_input_is_named_on_its_line() {
    let books = books().await;
    let client = &books.client;
    let before = products(client).await;
    let saved = save_recipe(client, &vanilla(&before), &before)
        .await
        .unwrap();
    let butter = ProductForm {
        active: false,
        ..ProductForm::from_dto(&before[BUTTER])
    };
    update_product(client, &before[BUTTER], &butter)
        .await
        .unwrap();

    let mut form = RecipeForm::from_dto(&saved);
    assert_eq!(form.lines[3].product_id, Some(before[BUTTER].id));
    form.lines.insert(0, RecipeLineForm::default());
    let errors = invalid(client, &form, &products(client).await).await;
    assert_eq!(found(&errors), [("lines[4].product", "inactive_product")]);

    let errors = invalid(client, &form, &before).await;
    assert_eq!(
        found(&errors),
        [
            ("form", "validation_error"),
            ("form_detail", "each product must be active"),
            ("lines[4].product", "line_refused"),
        ]
    );
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn viewer_sees_recipes_read_only() {
    assert!(screens_for(Role::Viewer).contains(&Screen::Production));
    assert!(!can_write(Role::Viewer));

    let books = books().await;
    let products = products(&books.client).await;
    let form = vanilla(&products);
    save_recipe(&books.client, &form, &products).await.unwrap();
    let request = CreateUserRequest {
        username: "luis".into(),
        display_name: "Luis".into(),
        password: "another good password".into(),
        role: Role::Viewer,
    };
    books.client.create_user(&request).await.unwrap();
    let viewer = ApiClient::new(books.client.base_url()).unwrap();
    viewer.login("luis", "another good password").await.unwrap();

    let recipes = viewer.recipes().await.unwrap();
    assert_eq!(recipe_rows(&recipes).len(), 1);
    assert_eq!(RecipeForm::from_dto(&recipes.recipes[0]).lines.len(), 5);
    match save_recipe(&viewer, &form, &products).await {
        Err(PostError::Failed(error)) => assert_eq!(error.code(), "forbidden"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    let error = remove_recipe(&viewer, products[CAKE].id).await.unwrap_err();
    assert_eq!(error.code(), "forbidden");
    books.close().await;
}

fn cake_recipe(products: &[ProductDto]) -> RecipeDto {
    let lines = [
        (FLOUR, "500", "g"),
        (SUGAR, "400", "g"),
        (EGG, "6", "pza"),
        (BUTTER, "0.25", "kg"),
        (MILK, "250", "mL"),
    ];
    recipe_of(products, "2", &lines)
}

fn recipe_of(products: &[ProductDto], yields: &str, lines: &[(usize, &str, &str)]) -> RecipeDto {
    RecipeDto {
        product_id: products[CAKE].id,
        name: products[CAKE].name.clone(),
        unit: products[CAKE].unit.clone(),
        yield_quantity: Quantity::parse(yields).unwrap(),
        notes: String::new(),
        lines: (0..)
            .zip(lines)
            .map(|(line_no, (index, quantity, unit))| {
                let quantity = Quantity::parse(quantity).unwrap();
                let product = &products[*index];
                RecipeLineDto {
                    line_no,
                    product_id: product.id,
                    name: product.name.clone(),
                    quantity,
                    unit: (*unit).into(),
                    stock_quantity: convert_quantity(quantity, unit, &product.unit).unwrap(),
                    stock_unit: product.unit.clone(),
                }
            })
            .collect(),
        updated_at: chrono::DateTime::UNIX_EPOCH,
        updated_by: Uuid::nil(),
    }
}

fn amounts(form: &ProductionForm) -> Vec<(&str, &str)> {
    form.inputs
        .iter()
        .map(|input| (input.quantity.as_str(), input.unit.as_str()))
        .collect()
}

fn typed(product: &ProductDto, quantity: &str, unit: &str) -> ProductionInputForm {
    ProductionInputForm {
        product_id: Some(product.id),
        quantity: quantity.into(),
        unit: unit.into(),
        edited: true,
        ..ProductionInputForm::default()
    }
}

async fn stocked(client: &ApiClient, products: &[ProductDto]) {
    let goods = [
        (FLOUR, "25", "18.00"),
        (SUGAR, "10", "26.00"),
        (EGG, "180", "3.00"),
        (BUTTER, "2000", "0.22"),
        (MILK, "12", "28.00"),
    ];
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
        lines: goods
            .iter()
            .map(|(index, quantity, price)| LineForm {
                product_id: Some(products[*index].id),
                quantity: (*quantity).into(),
                unit_price: (*price).into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            })
            .collect(),
    };
    let base = Currency::parse("MXN").unwrap();
    post_document(client, DraftKey::new(), &purchase, base, products, &[])
        .await
        .unwrap();
}

async fn refused_order(client: &ApiClient, form: &ProductionForm) -> FormErrors {
    match post_production(client, DraftKey::new(), form).await {
        Err(PostError::Invalid(errors)) => errors,
        other => panic!("expected form errors, got {other:?}"),
    }
}

#[test]
fn order_prefills_from_recipe() {
    let products = pantry();
    let recipe = cake_recipe(&products);
    let form = ProductionForm::from_recipe(&recipe, "10", "2026-01-05").unwrap();
    assert_eq!(form.product_id, Some(products[CAKE].id));
    assert_eq!(
        (form.date.as_str(), form.quantity.as_str()),
        ("2026-01-05", "10")
    );
    assert_eq!(
        amounts(&form),
        [
            ("2500", "g"),
            ("2000", "g"),
            ("30", "pza"),
            ("1.25", "kg"),
            ("1250", "mL")
        ]
    );
    let planned: Vec<(String, &str)> = form
        .inputs
        .iter()
        .map(|input| {
            (
                input.planned.unwrap().to_string(),
                input.planned_unit.as_str(),
            )
        })
        .collect();
    assert_eq!(planned[0], ("2500".to_owned(), "g"));
    assert_eq!(planned[3], ("1.25".to_owned(), "kg"));
    assert_eq!(form.variance(), vec![None; 5]);
    assert!(form.check_products(&products).is_empty());

    let pinch = recipe_of(
        &products,
        "100",
        &[(BUTTER, "0.25", "kg"), (FLOUR, "1", "g")],
    );
    let form = ProductionForm::from_recipe(&pinch, "1000", "2026-01-05").unwrap();
    assert_eq!(amounts(&form), [("2.5", "kg"), ("10", "g")]);
    let form = ProductionForm::from_recipe(&pinch, "101", "2026-01-05").unwrap();
    assert_eq!(amounts(&form), [("252.5", "g"), ("1", "g")]);
    let errors = ProductionForm::from_recipe(&pinch, "1", "2026-01-05").unwrap_err();
    assert_eq!(found(&errors), [("inputs[1].quantity", "too_little")]);
    let errors = ProductionForm::from_recipe(&recipe, "2.5", "2026-01-05").unwrap_err();
    assert_eq!(found(&errors), [("quantity", "whole_pieces")]);
    let errors = ProductionForm::from_recipe(&recipe, "", "2026-01-05").unwrap_err();
    assert_eq!(found(&errors), [("quantity", "required")]);
}

#[test]
fn edited_input_shows_variance() {
    let products = pantry();
    let recipe = cake_recipe(&products);
    let mut form = ProductionForm::from_recipe(&recipe, "10", "2026-01-05").unwrap();
    let mut variance = |quantity: &str, unit: &str| {
        form.inputs[0].quantity = quantity.into();
        form.inputs[0].unit = unit.into();
        form.typed(0, Some(&recipe));
        (form.variance()[0].clone(), form.inputs[0].edited)
    };
    assert_eq!(variance("2600", "g"), (Some("+100 g".into()), true));
    assert_eq!(variance("1400", "g"), (Some("-1,100 g".into()), true));
    assert_eq!(variance("2.6", "kg"), (Some("+0.1 kg".into()), true));
    assert_eq!(variance("2.5", "kg"), (None, false));
    assert_eq!(variance("", "kg"), (None, true));

    let pinch = recipe_of(&products, "2", &[(BUTTER, "0.5", "g")]);
    let mut form = ProductionForm::from_recipe(&pinch, "2", "2026-01-05").unwrap();
    form.inputs[0].quantity = "0.001".into();
    form.inputs[0].unit = "kg".into();
    assert_eq!(form.variance(), [Some("+0.5 g".into())]);
}

#[test]
fn new_quantity_keeps_what_the_user_typed() {
    let products = pantry();
    let recipe = cake_recipe(&products);
    let mut form = ProductionForm::from_recipe(&recipe, "10", "2026-01-05").unwrap();
    form.inputs[0].quantity = "2600".into();
    form.typed(0, Some(&recipe));
    form.inputs.remove(4);
    form.inputs.push(typed(&products[CAKE], "1", "pza"));

    form.quantity = "4".into();
    assert!(form.scale(Some(&recipe)).is_empty());
    assert_eq!(
        amounts(&form),
        [
            ("2600", "g"),
            ("800", "g"),
            ("12", "pza"),
            ("0.5", "kg"),
            ("1", "pza")
        ]
    );
    assert_eq!(form.inputs[0].planned.unwrap().to_string(), "1000");
    assert_eq!(form.variance()[0].as_deref(), Some("+1,600 g"));
    assert_eq!(form.inputs[4].planned, None);

    form.quantity = String::new();
    assert!(form.scale(Some(&recipe)).is_empty());
    assert_eq!(amounts(&form)[..2], [("2600", "g"), ("", "g")]);
    assert_eq!(form.variance(), vec![None; 5]);
}

#[test]
fn form_follows_a_changed_recipe() {
    let products = pantry();
    let old = recipe_of(
        &products,
        "2",
        &[(FLOUR, "500", "g"), (SUGAR, "400", "g"), (EGG, "6", "pza")],
    );
    let new = recipe_of(
        &products,
        "2",
        &[(FLOUR, "600", "g"), (EGG, "6", "pza"), (MILK, "250", "mL")],
    );
    let mut form = ProductionForm::from_recipe(&old, "2", "2026-01-05").unwrap();
    form.inputs.remove(2);
    form.inputs.push(ProductionInputForm::default());
    form.follow(Some(&old), Some(&new));
    form.scale(Some(&new));
    assert_eq!(amounts(&form), [("600", "g"), ("250", "mL")]);

    form.inputs[0].quantity = "700".into();
    form.typed(0, Some(&new));
    form.inputs.push(typed(&products[SUGAR], "1", "kg"));
    form.choose(Some(&new), None);
    assert_eq!(amounts(&form), [("1", "kg")]);
    form.choose(None, Some(&old));
    form.scale(Some(&old));
    assert_eq!(amounts(&form), [("500", "g"), ("400", "g"), ("6", "pza")]);
}

#[test]
fn order_rules_flagged_before_posting() {
    let mut products = pantry();
    products[BUTTER].active = false;
    let form = ProductionForm {
        date: "5 de enero".into(),
        product_id: Some(products[CAKE].id),
        quantity: "2.5".into(),
        memo: "a\nb".into(),
        inputs: vec![
            ProductionInputForm::default(),
            typed(&products[CAKE], "1", "pza"),
            typed(&products[FLOUR], "2.5", "g"),
            typed(&products[FLOUR], "1", "kg"),
            typed(&products[EGG], "", "pza"),
            typed(&products[BUTTER], "1", "g"),
        ],
        corrected: false,
    };
    assert_eq!(
        found(&form.check(&products)),
        [
            ("date", "invalid_date"),
            ("inputs[1].product", "own_input"),
            ("inputs[2].unit", "inexact_unit"),
            ("inputs[3].product", "repeated_input"),
            ("inputs[4].quantity", "required"),
            ("inputs[5].product", "inactive_product"),
            ("memo", "invalid_characters"),
            ("quantity", "whole_pieces"),
        ]
    );
    let empty = ProductionForm::default().check(&products);
    assert_eq!(
        found(&empty),
        [
            ("date", "required"),
            ("inputs", "nothing_entered"),
            ("product", "required"),
            ("quantity", "required"),
        ]
    );
}

#[test]
fn unit_cost_rounds_half_away_from_zero() {
    let cost = |total, quantity: &str| unit_cost(total, Quantity::parse(quantity).unwrap());
    assert_eq!(cost(49_700, "10"), Some(4_970));
    assert_eq!(cost(5, "2"), Some(3));
    assert_eq!(cost(100, "3"), Some(33));
    assert_eq!(cost(100, "0.5"), Some(200));
    assert_eq!(cost(100, "0"), None);
    assert_eq!(cost(i64::MAX, "0.001"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn posted_order_shows_unit_cost() {
    let books = books().await;
    let client = &books.client;
    let products = products(client).await;
    stocked(client, &products).await;
    let recipe = save_recipe(client, &vanilla(&products), &products)
        .await
        .unwrap();
    let mut form = ProductionForm::from_recipe(&recipe, "10", "2026-01-05").unwrap();
    form.memo = " Pedido de Ana ".into();
    let first = post_production(client, DraftKey::new(), &form)
        .await
        .unwrap();
    assert_eq!((first.total_cost, first.unit_cost), (49_700, Some(4_970)));
    assert_eq!(first.operation.header.memo, "Pedido de Ana");

    let butter_and_flour = ProductionForm {
        date: "2026-01-06".into(),
        quantity: "4".into(),
        inputs: vec![
            ProductionInputForm::default(),
            typed(&products[BUTTER], "0.1", "kg"),
            typed(&products[FLOUR], "1", ""),
        ],
        ..form.clone()
    };
    let second = post_production(client, DraftKey::new(), &butter_and_flour)
        .await
        .unwrap();
    assert_eq!((second.total_cost, second.unit_cost), (4_000, Some(1_000)));
    let cancel = CancelRequest {
        date: butter_and_flour.date.parse().unwrap(),
        memo: None,
    };
    client
        .cancel_operation(second.operation_id, Uuid::now_v7(), &cancel)
        .await
        .unwrap();

    let recent = latest_orders(client).await.unwrap();
    let ids: Vec<Uuid> = recent.iter().map(|order| order.id).collect();
    assert_eq!(ids, [second.operation_id, first.operation_id]);
    let mxn = Currency::parse("MXN").unwrap();
    let rows = order_rows(&recent, mxn);
    assert_eq!(
        (rows[0].status_key, rows[1].status_key),
        ("cancelled", "active")
    );
    assert_eq!(rows[1].product, "Pastel de vainilla");
    assert_eq!(rows[1].quantity, "10 pza");
    assert_eq!(rows[1].total_cost, "$497.00");
    assert_eq!(rows[1].unit_cost, "$49.70");
    assert_eq!(rows[0].product, "Pastel de vainilla");
    assert_eq!(rows[0].quantity, "4 pza");
    assert_eq!(rows[0].total_cost, "$40.00");
    assert_eq!(rows[0].unit_cost, "$10.00");

    let mut without = recent;
    without[1].produced = None;
    let bare = order_rows(&without, mxn);
    assert_eq!(bare[0], rows[0]);
    assert_eq!(
        (bare[1].date.as_str(), bare[1].status_key),
        ("2026-01-05", "active")
    );
    assert_eq!(
        (bare[1].product.as_str(), bare[1].total_cost.as_str()),
        ("", "")
    );
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn order_list_needs_one_request() {
    let books = books().await;
    let products = products(&books.client).await;
    stocked(&books.client, &products).await;
    let form = ProductionForm {
        date: "2026-01-05".into(),
        product_id: Some(products[CAKE].id),
        quantity: "2".into(),
        memo: String::new(),
        inputs: vec![typed(&products[EGG], "3", "pza")],
        corrected: false,
    };
    for _ in 0..6 {
        post_production(&books.client, DraftKey::new(), &form)
            .await
            .unwrap();
    }
    let (client, proxy) = Proxy::before(&books.client).await;
    let recent = latest_orders(&client).await.unwrap();
    let rows = order_rows(&recent, Currency::parse("MXN").unwrap());
    assert_eq!(proxy.take_gets(), ["operations"]);
    assert_eq!(rows.len(), 6);
    for row in rows {
        assert_eq!(row.product, "Pastel de vainilla");
        assert_eq!(row.quantity, "2 pza");
        assert_eq!(
            (row.total_cost.as_str(), row.unit_cost.as_str()),
            ("$9.00", "$4.50")
        );
    }
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn short_flour_lands_on_its_line() {
    let books = books().await;
    let client = &books.client;
    let products = products(client).await;
    stocked(client, &products).await;
    let mut form = ProductionForm {
        date: "2026-01-05".into(),
        product_id: Some(products[CAKE].id),
        quantity: "10".into(),
        memo: String::new(),
        inputs: vec![
            typed(&products[EGG], "30", "pza"),
            ProductionInputForm::default(),
            typed(&products[FLOUR], "26", "kg"),
        ],
        corrected: false,
    };
    let errors = refused_order(client, &form).await;
    assert_eq!(errors.get("inputs[2].quantity"), Some("insufficient_stock"));
    assert_eq!(errors.get("form"), Some("insufficient_stock"));

    let butter = ProductForm {
        active: false,
        ..ProductForm::from_dto(&products[BUTTER])
    };
    update_product(client, &products[BUTTER], &butter)
        .await
        .unwrap();
    form.inputs[2] = typed(&products[BUTTER], "1", "g");
    let errors = refused_order(client, &form).await;
    assert_eq!(errors.get("inputs[2].product"), Some("line_refused"));
    assert_eq!(errors.get("form"), Some("validation_error"));
    assert!(latest_orders(client).await.unwrap().is_empty());
    books.close().await;
}

#[tokio::test]
async fn unanswered_order_may_be_recorded() {
    let products = pantry();
    let form = ProductionForm::from_recipe(&cake_recipe(&products), "10", "2026-01-05").unwrap();
    match post_production(&unreachable(), DraftKey::new(), &form).await {
        Err(PostError::Failed(error)) => assert!(may_be_recorded(&error), "{error:?}"),
        other => panic!("expected a failure, got {other:?}"),
    }
    let api = |status| ClientError::Api {
        status,
        code: "code".into(),
        message: "message".into(),
        details: None,
    };
    assert!(may_be_recorded(&ClientError::Timeout));
    assert!(may_be_recorded(&ClientError::Decode(String::new())));
    assert!(may_be_recorded(&api(500)));
    assert!(!may_be_recorded(&api(403)));
    assert!(!may_be_recorded(&ClientError::Tls(String::new())));
    assert!(!may_be_recorded(&ClientError::Unauthenticated));
    assert!(!may_be_recorded(&ClientError::Busy { retry_after: None }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn posted_order_takes_its_place_in_the_list() {
    let books = books().await;
    let client = &books.client;
    let products = products(client).await;
    stocked(client, &products).await;
    let mut form = ProductionForm {
        date: "2026-01-06".into(),
        product_id: Some(products[CAKE].id),
        quantity: "1".into(),
        memo: String::new(),
        inputs: vec![typed(&products[EGG], "3", "pza")],
        corrected: false,
    };
    let first = post_production(client, DraftKey::new(), &form)
        .await
        .unwrap();
    form.date = "2026-01-05".into();
    let earlier = post_production(client, DraftKey::new(), &form)
        .await
        .unwrap();
    let mut recent = Vec::new();
    for order in [&earlier, &first, &first] {
        keep_posted(&mut recent, listed_order(&order.operation, &products));
    }
    assert_eq!(recent, latest_orders(client).await.unwrap());

    for _ in 0..=RECENT_LIMIT {
        let mut order = first.operation.header.clone();
        order.id = Uuid::now_v7();
        keep_posted(&mut recent, order);
    }
    assert_eq!(recent.len(), RECENT_LIMIT as usize);
    assert!(recent.iter().all(|order| order.id != earlier.operation_id));
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_order_of_free_ingredients_says_what_to_do() {
    let books = books().await;
    let client = &books.client;
    let products = products(client).await;
    let base = Currency::parse("MXN").unwrap();
    let counted = AdjustmentForm {
        date: "2026-01-04".into(),
        kind: AdjustmentKind::Count,
        direction: AdjustmentDirection::In,
        memo: String::new(),
        lines: [(MILK, "0"), (EGG, "10.00")]
            .into_iter()
            .map(|(index, value)| AdjustmentLineForm {
                product_id: Some(products[index].id),
                quantity: "5".into(),
                value: value.into(),
                serials: Vec::new(),
            })
            .collect(),
    };
    post_adjustment(client, DraftKey::new(), &counted, base, &products)
        .await
        .unwrap();
    let form = ProductionForm {
        date: "2026-01-05".into(),
        product_id: Some(products[CAKE].id),
        quantity: "1".into(),
        memo: String::new(),
        inputs: vec![typed(&products[MILK], "1", "L")],
        corrected: false,
    };
    let errors = refused_order(client, &form).await;
    assert_eq!(errors.get("form"), Some("order_without_cost"));
    assert_eq!(errors.get("form_detail"), None);
    books.close().await;
}
