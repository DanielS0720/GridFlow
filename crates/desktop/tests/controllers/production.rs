use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::recipes::RecipeDto;
use gridflow_api::routes::users::CreateUserRequest;
use gridflow_client::{ApiClient, parse_server_url};
use gridflow_core::Quantity;
use gridflow_desktop::controller::catalogs::{ProductForm, create_product, update_product};
use gridflow_desktop::controller::documents::PostError;
use gridflow_desktop::controller::my_account::local_time;
use gridflow_desktop::controller::production::{
    RecipeForm, RecipeLineForm, create_recipe, keep_saved, missing_products, recipe_inputs,
    recipe_outputs, recipe_rows, remove_recipe, save_recipe, unit_options,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::controller::{Screen, can_write, screens_for};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{ProductKind, Role};
use tempfile::TempDir;
use uuid::Uuid;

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
