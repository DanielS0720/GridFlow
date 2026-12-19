mod common;

use chrono::NaiveDate;
use common::{TestApp, created, get, spawn_app_at};
use gridflow_api::ops::PaymentTerms;
use gridflow_api::ops::purchase::{PurchaseLine, PurchaseRequest};
use gridflow_api::ops::sale::{SaleLine, SaleRequest};
use gridflow_api::ops::settlement::{AllocationRequest, SettlementRequest};
use gridflow_api::routes::auth::MeResponse;
use gridflow_api::routes::business_profile::BusinessProfileDto;
use gridflow_api::routes::health::HealthResponse;
use gridflow_api::routes::open_items::OpenItemsResponse;
use gridflow_api::routes::operations::OperationsResponse;
use gridflow_api::routes::products::ProductsResponse;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_api::routes::reports::{
    ExpensesReport, FixedAssetsReport, IncomeStatementReport, InventoryReport, MoneyAccountsReport,
    OpenItemsReport, SalesReport, VatReport,
};
use gridflow_api::routes::settings::{SettingsDto, UpdateSettingsRequest};
use gridflow_core::{Quantity, TaxTreatment};
use gridflow_store::OperationKind;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

const MARCH: &str = "period=month&year=2027&month=3";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 3, 31).unwrap()
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 3, d).unwrap()
}

async fn send<T: Serialize>(
    app: &TestApp,
    method: reqwest::Method,
    path: &str,
    token: &str,
    body: &T,
) -> (u16, Value) {
    let response = app
        .client
        .request(method, app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

async fn typed<T: Serialize>(app: &TestApp, path: &str, token: &str, body: &T) -> Value {
    let (status, body) = send(app, reqwest::Method::POST, path, token, body).await;
    assert_eq!(status, 201, "{path}: {body}");
    body
}

async fn update_settings(app: &TestApp, token: &str, request: &UpdateSettingsRequest) -> Value {
    let (status, body) = send(app, reqwest::Method::PATCH, "/settings", token, request).await;
    assert_eq!(status, 200, "{body}");
    body
}

fn settings_patch() -> UpdateSettingsRequest {
    UpdateSettingsRequest {
        business_name: None,
        serial_threshold: None,
        fiscal_year_start_month: None,
        tax_regime: None,
        report_language: None,
        vat_rates_bp: None,
    }
}

fn round_trip<T: Serialize + DeserializeOwned>(label: &str, body: &Value) -> T {
    let value: T = serde_json::from_value(body.clone())
        .unwrap_or_else(|error| panic!("{label}: {error}: {body}"));
    assert_eq!(&serde_json::to_value(&value).unwrap(), body, "{label}");
    value
}

async fn product_with_revenue(app: &TestApp, token: &str) -> Uuid {
    let category = created(
        app,
        "/categories",
        token,
        "category",
        &json!({ "name": "Product sales", "level": "revenue" }),
    )
    .await;
    let product = created(
        app,
        "/products",
        token,
        "product",
        &json!({ "name": "Cable", "kind": "resale", "unit": "pza", "revenue_category_id": category["id"] }),
    )
    .await;
    product["id"].as_str().unwrap().parse().unwrap()
}

async fn cash_account(app: &TestApp, token: &str) -> Uuid {
    let account = created(
        app,
        "/money-accounts",
        token,
        "money_account",
        &json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
    )
    .await;
    account["id"].as_str().unwrap().parse().unwrap()
}

fn purchase(product_id: Uuid) -> PurchaseRequest {
    PurchaseRequest {
        date: day(1),
        contact_id: None,
        currency: "MXN".into(),
        rate: None,
        memo: Some("Stock".into()),
        payment: PaymentTerms::Credit { due_date: None },
        lines: vec![PurchaseLine {
            product_id,
            quantity: Quantity::parse("5").unwrap(),
            unit_price: 50000,
            tax: TaxTreatment::Exempt,
            serials: None,
        }],
    }
}

fn sale(product_id: Uuid) -> SaleRequest {
    SaleRequest {
        date: day(2),
        contact_id: None,
        currency: "MXN".into(),
        rate: None,
        memo: None,
        payment: PaymentTerms::Credit {
            due_date: Some(day(30)),
        },
        lines: vec![SaleLine {
            product_id,
            quantity: Quantity::parse("2").unwrap(),
            unit_price: 150000,
            tax: TaxTreatment::Rate { basis_points: 1600 },
            serials: None,
        }],
    }
}

async fn receivable_id(app: &TestApp, token: &str) -> (Uuid, i64) {
    let (status, body) = get(app, "/open-items?kind=receivable", token).await;
    assert_eq!(status, 200, "{body}");
    let items = round_trip::<OpenItemsResponse>("open items", &body);
    let item = &items.open_items[0];
    (item.id, item.outstanding)
}

#[tokio::test]
async fn serialized_requests_are_accepted() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let product_id = product_with_revenue(&app, &token).await;
    let account_id = cash_account(&app, &token).await;
    typed(&app, "/purchases", &token, &purchase(product_id)).await;
    typed(&app, "/sales", &token, &sale(product_id)).await;
    let (open_item_id, outstanding) = receivable_id(&app, &token).await;
    assert_eq!(outstanding, 348000);
    let collection = SettlementRequest {
        date: day(3),
        money_account_id: account_id,
        amount: outstanding,
        rate: None,
        memo: None,
        allocations: vec![AllocationRequest {
            open_item_id,
            amount: outstanding,
        }],
    };
    typed(&app, "/collections", &token, &collection).await;
    let (_, outstanding) = receivable_id(&app, &token).await;
    assert_eq!(outstanding, 0);
    let request = UpdateSettingsRequest {
        business_name: Some("Acme Wholesale".into()),
        report_language: Some("en".into()),
        vat_rates_bp: Some(vec![800, 1600, 0]),
        ..settings_patch()
    };
    let settings = update_settings(&app, &token, &request).await;
    assert_eq!(settings["business_name"], "Acme Wholesale");
    assert_eq!(settings["report_language"], "en");
    assert_eq!(settings["vat_rates_bp"], json!([800, 1600, 0]));
}

#[tokio::test]
async fn settings_patch_null_clears_and_absent_keeps() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let set = UpdateSettingsRequest {
        serial_threshold: Some(Some(5_000_000)),
        ..settings_patch()
    };
    assert_eq!(
        serde_json::to_value(&set).unwrap(),
        json!({ "serial_threshold": 5_000_000 })
    );
    let settings = update_settings(&app, &token, &set).await;
    assert_eq!(settings["serial_threshold"], 5_000_000);
    let keep = UpdateSettingsRequest {
        fiscal_year_start_month: Some(4),
        ..settings_patch()
    };
    assert_eq!(
        serde_json::to_value(&keep).unwrap(),
        json!({ "fiscal_year_start_month": 4 })
    );
    let settings = update_settings(&app, &token, &keep).await;
    assert_eq!(settings["serial_threshold"], 5_000_000);
    assert_eq!(settings["fiscal_year_start_month"], 4);
    let clear = UpdateSettingsRequest {
        serial_threshold: Some(None),
        ..settings_patch()
    };
    assert_eq!(
        serde_json::to_value(&clear).unwrap(),
        json!({ "serial_threshold": null })
    );
    let settings = update_settings(&app, &token, &clear).await;
    assert!(settings["serial_threshold"].is_null(), "{settings}");
    assert_eq!(settings["fiscal_year_start_month"], 4);
}

#[tokio::test]
async fn responses_deserialize_into_their_types() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let product_id = product_with_revenue(&app, &token).await;
    cash_account(&app, &token).await;
    typed(&app, "/purchases", &token, &purchase(product_id)).await;
    let posted = typed(&app, "/sales", &token, &sale(product_id)).await;
    let posted = round_trip::<PostedOperationResponse>("posted sale", &posted);
    assert_eq!(posted.operation.header.kind, OperationKind::Sale);
    let health = app
        .client
        .get(app.url("/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let health = round_trip::<HealthResponse>("health", &health);
    assert_eq!(health.status, "ok");
    let read = |path: &'static str| {
        let app = &app;
        let token = &token;
        async move {
            let (status, body) = get(app, path, token).await;
            assert_eq!(status, 200, "{path}: {body}");
            body
        }
    };
    let me = round_trip::<MeResponse>("me", &read("/auth/me").await);
    assert_eq!(me.user.username, "daniel");
    round_trip::<SettingsDto>("settings", &read("/settings").await);
    round_trip::<BusinessProfileDto>("business profile", &read("/business-profile").await);
    let products = round_trip::<ProductsResponse>("products", &read("/products").await);
    assert_eq!(products.products.len(), 1);
    let operations = round_trip::<OperationsResponse>("operations", &read("/operations").await);
    assert_eq!(operations.operations.len(), 2);
    round_trip::<OpenItemsResponse>("open items", &read("/open-items?kind=payable").await);
    let report = |name: &str| format!("/reports/{name}?{MARCH}");
    let get_report = |name: &'static str| {
        let path = report(name);
        let app = &app;
        let token = &token;
        async move {
            let (status, body) = get(app, &path, token).await;
            assert_eq!(status, 200, "{path}: {body}");
            body
        }
    };
    round_trip::<IncomeStatementReport>("income", &get_report("income-statement").await);
    round_trip::<ExpensesReport>("expenses", &get_report("expenses").await);
    round_trip::<SalesReport>("sales", &get_report("sales").await);
    round_trip::<VatReport>("vat", &get_report("vat").await);
    round_trip::<InventoryReport>("inventory", &get_report("inventory").await);
    round_trip::<OpenItemsReport>("receivables", &get_report("receivables").await);
    round_trip::<OpenItemsReport>("payables", &get_report("payables").await);
    round_trip::<MoneyAccountsReport>("money accounts", &get_report("money-accounts").await);
    round_trip::<FixedAssetsReport>("fixed assets", &get_report("fixed-assets").await);
}
