use chrono::NaiveDate;
use gridflow_api::ops::money::OwnerMovementRequest;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::products::ProductDto;
use gridflow_client::ApiClient;
use gridflow_core::{CategoryLevel, Currency, Quantity};
use gridflow_desktop::controller::catalogs::{
    CategoryForm, ContactForm, MoneyAccountForm, ProductForm, SaveError, category_rows,
    contact_rows, create_category, create_contact, create_money_account, create_product,
    format_quantity, list_serials, money_account_rows, product_rows, unit_choices, unit_for_kind,
    update_category, update_contact, update_money_account, update_product,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{ContactKind, MoneyAccountKind, ProductKind};
use tempfile::TempDir;
use uuid::Uuid;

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
    let store = MemoryStore::new();
    let (backend, client, _) = connect(&mode, &store, None).await;
    let form = SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let session = setup(&client, &form).await.unwrap();
    Books {
        _dir: dir,
        backend,
        client: session.client,
    }
}

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

fn cable() -> ProductForm {
    ProductForm {
        sku: " CAB-1 ".into(),
        name: " USB cable ".into(),
        kind: ProductKind::Resale,
        unit: "pza".into(),
        ..ProductForm::default()
    }
}

async fn product(client: &ApiClient, id: Uuid) -> ProductDto {
    client
        .products()
        .await
        .unwrap()
        .products
        .into_iter()
        .find(|product| product.id == id)
        .unwrap()
}

fn invalid(error: SaveError) -> Vec<(String, String)> {
    match error {
        SaveError::Invalid(errors) => errors.0.into_iter().collect(),
        SaveError::Failed(other) => panic!("expected form errors, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_and_edit_each_catalog() {
    let books = books().await;
    let client = &books.client;

    let revenue = create_category(
        client,
        &CategoryForm {
            name: "Ventas de mostrador".into(),
            level: CategoryLevel::Revenue,
            active: true,
        },
    )
    .await
    .unwrap();
    let mut form = cable();
    form.revenue_category_id = Some(revenue);
    form.serial_tracked = true;
    let product_id = create_product(client, &form).await.unwrap();
    let created = product(client, product_id).await;
    assert_eq!(created.sku.as_deref(), Some("CAB-1"));
    assert_eq!(created.name, "USB cable");
    assert_eq!(created.revenue_category_id, Some(revenue));
    assert!(created.serial_tracked);

    let mut edit = ProductForm::from_dto(&created);
    edit.name = "USB cable 1 m".into();
    edit.sku = String::new();
    edit.revenue_category_id = None;
    update_product(client, &created, &edit).await.unwrap();
    let edited = product(client, product_id).await;
    assert_eq!(edited.name, "USB cable 1 m");
    assert_eq!(edited.sku, None);
    assert_eq!(edited.revenue_category_id, None);
    let rows = product_rows(&client.products().await.unwrap().products);
    assert_eq!(rows.active.len(), 1);
    assert_eq!(rows.active[0].name, "USB cable 1 m");
    assert_eq!(rows.active[0].sku, "");
    assert_eq!(rows.active[0].kind_label_key, "resale");
    assert_eq!(rows.active[0].on_hand, "0");
    assert!(rows.active[0].serial_tracked);
    assert!(
        list_serials(client, product_id, mxn())
            .await
            .unwrap()
            .is_empty()
    );

    let categories = client.categories().await.unwrap().categories;
    let current = categories.iter().find(|c| c.id == revenue).unwrap();
    let mut edit = CategoryForm::from_dto(current);
    edit.name = "Ventas en tienda".into();
    update_category(client, current, &edit).await.unwrap();
    let rows = category_rows(&client.categories().await.unwrap().categories);
    let row = rows.active.iter().find(|row| row.id == revenue).unwrap();
    assert_eq!(row.name, "Ventas en tienda");
    assert_eq!(row.level_key, "revenue");

    let contact_id = create_contact(
        client,
        &ContactForm {
            name: "Ferretería Pérez".into(),
            kind: ContactKind::Supplier,
            tax_id: " XAXX010101000 ".into(),
            active: true,
        },
    )
    .await
    .unwrap();
    let contacts = client.contacts().await.unwrap().contacts;
    let current = contacts.iter().find(|c| c.id == contact_id).unwrap();
    assert_eq!(current.tax_id.as_deref(), Some("XAXX010101000"));
    let mut edit = ContactForm::from_dto(current);
    edit.tax_id = "  ".into();
    update_contact(client, current, &edit).await.unwrap();
    let rows = contact_rows(&client.contacts().await.unwrap().contacts);
    assert_eq!(rows.active.len(), 1);
    assert_eq!(rows.active[0].name, "Ferretería Pérez");
    assert_eq!(rows.active[0].tax_id, "");
    assert_eq!(rows.active[0].kind_label_key, "supplier");

    let account_id = create_money_account(
        client,
        &MoneyAccountForm {
            name: "Cuenta en dólares".into(),
            kind: MoneyAccountKind::Bank,
            currency: " usd ".into(),
            active: true,
        },
    )
    .await
    .unwrap();
    client
        .owner_contribution(
            Uuid::now_v7(),
            &OwnerMovementRequest {
                date: NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
                money_account_id: account_id,
                amount: 123_456,
                rate: Some("17.500000".into()),
                memo: None,
            },
        )
        .await
        .unwrap();
    let accounts = client.money_accounts().await.unwrap().money_accounts;
    let current = accounts.iter().find(|a| a.id == account_id).unwrap();
    let mut edit = MoneyAccountForm::from_dto(current);
    edit.name = "Banco USD".into();
    update_money_account(client, current, &edit).await.unwrap();
    let rows = money_account_rows(
        &client.money_accounts().await.unwrap().money_accounts,
        mxn(),
    );
    let row = rows.active.iter().find(|row| row.id == account_id).unwrap();
    assert_eq!(row.name, "Banco USD");
    assert_eq!(row.currency, "USD");
    assert_eq!(row.kind_label_key, "bank");
    assert_eq!(row.balance, "1,234.56");
    assert_eq!(row.balance_base, "21,604.80");

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_sku_shows_sku_taken() {
    let books = books().await;
    let client = &books.client;
    create_product(client, &cable()).await.unwrap();

    let mut again = cable();
    again.sku = "cab-1".into();
    again.name = "Another cable".into();
    let errors = invalid(create_product(client, &again).await.unwrap_err());
    assert_eq!(errors, vec![("sku".to_owned(), "sku_taken".to_owned())]);

    let mut same_name = cable();
    same_name.sku = "CAB-2".into();
    same_name.name = "usb CABLE".into();
    let errors = invalid(create_product(client, &same_name).await.unwrap_err());
    assert_eq!(errors, vec![("name".to_owned(), "name_taken".to_owned())]);

    let empty = ProductForm {
        kind: ProductKind::Service,
        serial_tracked: true,
        ..ProductForm::default()
    };
    let errors = invalid(create_product(client, &empty).await.unwrap_err());
    assert_eq!(
        errors,
        vec![
            ("name".to_owned(), "required".to_owned()),
            ("serial_tracked".to_owned(), "service_no_serial".to_owned()),
            ("unit".to_owned(), "required".to_owned()),
        ]
    );
    assert_eq!(client.products().await.unwrap().products.len(), 1);

    let errors = invalid(
        create_money_account(
            client,
            &MoneyAccountForm {
                name: "Caja".into(),
                currency: "pesos".into(),
                ..MoneyAccountForm::default()
            },
        )
        .await
        .unwrap_err(),
    );
    assert_eq!(
        errors,
        vec![("currency".to_owned(), "invalid_currency".to_owned())]
    );

    books.close().await;
}

#[test]
fn update_sends_only_changed_fields() {
    let category = Uuid::now_v7();
    let current = ProductDto {
        id: Uuid::now_v7(),
        sku: Some("CAB-1".into()),
        name: "USB cable".into(),
        kind: ProductKind::Resale,
        serial_tracked: false,
        unit: "pza".into(),
        revenue_category_id: Some(category),
        active: true,
        on_hand: Quantity::ZERO,
        stock_value_base: 0,
    };
    let unchanged = ProductForm::from_dto(&current);
    let request = unchanged.to_update(&current).unwrap();
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({})
    );

    let mut renamed = ProductForm::from_dto(&current);
    renamed.name = " USB cable 2 m ".into();
    let request = renamed.to_update(&current).unwrap();
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({ "name": "USB cable 2 m" })
    );

    let mut cleared = ProductForm::from_dto(&current);
    cleared.sku = "  ".into();
    cleared.revenue_category_id = None;
    cleared.active = false;
    let request = cleared.to_update(&current).unwrap();
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({ "sku": null, "revenue_category_id": null, "active": false })
    );

    let mut bad = ProductForm::from_dto(&current);
    bad.name = "x".repeat(201);
    assert_eq!(
        bad.to_update(&current)
            .unwrap_err()
            .0
            .get("name")
            .map(String::as_str),
        Some("name_too_long")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inactive_items_are_listed_apart() {
    let books = books().await;
    let client = &books.client;
    let kept = create_product(client, &cable()).await.unwrap();
    let mut other = cable();
    other.sku = "CAB-2".into();
    other.name = "HDMI cable".into();
    let retired = create_product(client, &other).await.unwrap();
    let current = product(client, retired).await;
    let mut edit = ProductForm::from_dto(&current);
    edit.active = false;
    update_product(client, &current, &edit).await.unwrap();

    let rows = product_rows(&client.products().await.unwrap().products);
    assert_eq!(
        rows.active.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![kept]
    );
    assert_eq!(
        rows.inactive.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![retired]
    );
    assert!(!rows.inactive[0].active);

    let contact = create_contact(
        client,
        &ContactForm {
            name: "Cliente de mostrador".into(),
            ..ContactForm::default()
        },
    )
    .await
    .unwrap();
    let contacts = client.contacts().await.unwrap().contacts;
    let mut edit = ContactForm::from_dto(&contacts[0]);
    edit.active = false;
    update_contact(client, &contacts[0], &edit).await.unwrap();
    let rows = contact_rows(&client.contacts().await.unwrap().contacts);
    assert!(rows.active.is_empty());
    assert_eq!(rows.inactive[0].id, contact);

    let accounts: Vec<MoneyAccountDto> = client.money_accounts().await.unwrap().money_accounts;
    let rows = money_account_rows(&accounts, mxn());
    assert_eq!(rows.active.len() + rows.inactive.len(), accounts.len());

    let categories = client.categories().await.unwrap().categories;
    let first = &categories[0];
    let mut edit = CategoryForm::from_dto(first);
    edit.active = false;
    update_category(client, first, &edit).await.unwrap();
    let rows = category_rows(&client.categories().await.unwrap().categories);
    assert_eq!(rows.inactive.len(), 1);
    assert_eq!(rows.inactive[0].id, first.id);
    assert_eq!(rows.active.len(), categories.len() - 1);

    books.close().await;
}

#[test]
fn raw_material_defaults_to_kilograms() {
    assert_eq!(unit_choices(), ["kg", "g", "L", "mL", "pza"]);
    assert_eq!(unit_for_kind(ProductKind::RawMaterial, "", false), "kg");
    assert_eq!(unit_for_kind(ProductKind::FinishedGood, "kg", false), "pza");
    assert_eq!(unit_for_kind(ProductKind::Resale, "pza", false), "");
    assert_eq!(unit_for_kind(ProductKind::Service, "kg", false), "");
    assert_eq!(unit_for_kind(ProductKind::RawMaterial, "g", true), "g");
    assert_eq!(unit_for_kind(ProductKind::RawMaterial, "", true), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn free_text_unit_still_allowed() {
    let books = books().await;
    let form = ProductForm {
        name: "Fondant".into(),
        kind: ProductKind::RawMaterial,
        unit: unit_for_kind(ProductKind::RawMaterial, " charola ", true),
        ..ProductForm::default()
    };
    let id = create_product(&books.client, &form).await.unwrap();
    assert_eq!(product(&books.client, id).await.unit, "charola");
    books.close().await;
}

#[test]
fn on_hand_is_grouped_like_amounts() {
    assert_eq!(format_quantity(Quantity::ZERO), "0");
    assert_eq!(format_quantity(Quantity::from_milli(999_000)), "999");
    assert_eq!(format_quantity(Quantity::from_milli(1_234_500)), "1,234.5");
    assert_eq!(
        format_quantity(Quantity::from_milli(12_345_678_125)),
        "12,345,678.125"
    );
    assert_eq!(format_quantity(Quantity::from_milli(-1_000_000)), "-1,000");
    let product = ProductDto {
        id: Uuid::now_v7(),
        sku: None,
        name: "Cable".into(),
        kind: ProductKind::Resale,
        serial_tracked: false,
        unit: "m".into(),
        revenue_category_id: None,
        active: true,
        on_hand: Quantity::from_milli(1_500_250),
        stock_value_base: 0,
    };
    assert_eq!(product_rows(&[product]).active[0].on_hand, "1,500.25");
}
