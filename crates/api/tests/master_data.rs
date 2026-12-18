mod common;

use chrono::{NaiveDate, Utc};
use common::{TestApp, engines};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, Quantity, SystemAccount};
use gridflow_store::{
    InventoryLayer, MoneyMovement, Operation, OperationKind, OperationStatus, Role, SerialItem,
    SerialStatus,
};
use reqwest::{Method, Response};
use serde_json::{Value, json};
use uuid::Uuid;

async fn call(app: &TestApp, method: Method, path: &str, token: &str, body: &Value) -> Response {
    app.client
        .request(method, app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap()
}

async fn get(app: &TestApp, path: &str, token: &str) -> Response {
    app.client
        .get(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

async fn post(app: &TestApp, path: &str, token: &str, body: &Value) -> Response {
    call(app, Method::POST, path, token, body).await
}

async fn patch(app: &TestApp, path: &str, token: &str, body: &Value) -> Response {
    call(app, Method::PATCH, path, token, body).await
}

async fn created(app: &TestApp, path: &str, token: &str, key: &str, body: &Value) -> Value {
    let response = post(app, path, token, body).await;
    assert_eq!(response.status(), 201, "{} {path}", app.engine);
    let mut body: Value = response.json().await.unwrap();
    body[key].take()
}

async fn assert_error(app: &TestApp, response: Response, status: u16, code: &str) {
    let actual = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(actual, status, "{}: {body}", app.engine);
    assert_eq!(body["code"], code, "{}: {body}", app.engine);
    assert!(
        body["message"].as_str().is_some_and(|m| !m.is_empty()),
        "{}: {body}",
        app.engine
    );
}

async fn list(app: &TestApp, path: &str, token: &str, key: &str) -> Vec<Value> {
    let response = get(app, path, token).await;
    assert_eq!(response.status(), 200, "{}: GET {path}", app.engine);
    let body: Value = response.json().await.unwrap();
    body[key].as_array().unwrap().clone()
}

fn id_of(row: &Value) -> String {
    row["id"].as_str().unwrap().to_owned()
}

async fn category_id(app: &TestApp, token: &str, level: &str, name: &str) -> String {
    let categories = list(app, "/categories", token, "categories").await;
    let found = categories
        .iter()
        .find(|c| c["level"] == level && c["name"] == name)
        .unwrap();
    id_of(found)
}

fn seeded(categories: &[Value]) -> Vec<(String, String)> {
    categories
        .iter()
        .map(|c| {
            (
                c["level"].as_str().unwrap().to_owned(),
                c["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pair(level: &str, name: &str) -> (String, String) {
    (level.to_owned(), name.to_owned())
}

fn setup_body(extra: Value) -> Value {
    let mut body = json!({
        "business_name": "Acme Supplies",
        "base_currency": "MXN",
        "username": "daniel",
        "display_name": "Daniel Suarez",
        "password": "correct horse battery",
    });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

async fn setup(app: &TestApp, extra: Value) {
    let response = post(app, "/setup", "", &setup_body(extra)).await;
    assert_eq!(response.status(), 201, "{}: POST /setup", app.engine);
}

#[tokio::test]
async fn setup_seeds_spanish_categories_by_default() {
    for app in engines().await {
        setup(&app, json!({})).await;
        let token = app.owner_token().await;
        let categories = list(&app, "/categories", &token, "categories").await;
        assert_eq!(categories.len(), 12, "{}", app.engine);
        assert!(categories.iter().all(|c| c["active"] == true));
        let seeds = seeded(&categories);
        assert!(seeds.contains(&pair("operating_expenses", "Renta")));
        assert!(seeds.contains(&pair("revenue", "Ventas")));
        assert!(seeds.contains(&pair("income_tax", "ISR")));
        assert!(!seeds.contains(&pair("operating_expenses", "Rent")));
    }
}

#[tokio::test]
async fn setup_seeds_english_categories_on_request() {
    for app in engines().await {
        setup(&app, json!({ "locale": "en" })).await;
        let token = app.owner_token().await;
        let seeds = seeded(&list(&app, "/categories", &token, "categories").await);
        assert_eq!(seeds.len(), 12, "{}", app.engine);
        assert!(seeds.contains(&pair("operating_expenses", "Rent")));
        assert!(seeds.contains(&pair("revenue", "Sales")));
        assert!(seeds.contains(&pair("income_tax", "Income tax")));
        assert!(!seeds.contains(&pair("operating_expenses", "Renta")));
    }
}

#[tokio::test]
async fn setup_rejects_an_unknown_locale_and_seeds_nothing() {
    for app in engines().await {
        let response = post(&app, "/setup", "", &setup_body(json!({ "locale": "fr" }))).await;
        assert_error(&app, response, 422, "validation_error").await;
        setup(&app, json!({})).await;
        let token = app.owner_token().await;
        assert_eq!(
            list(&app, "/categories", &token, "categories").await.len(),
            12
        );
    }
}

#[tokio::test]
async fn viewer_cannot_create_but_can_list() {
    for app in engines().await {
        let viewer = app.viewer_token().await;
        let bodies = [
            (
                "/categories",
                json!({ "name": "Extra", "level": "revenue" }),
            ),
            ("/contacts", json!({ "name": "Ana", "kind": "customer" })),
            (
                "/money-accounts",
                json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
            ),
            (
                "/products",
                json!({ "name": "Cable", "kind": "resale", "unit": "pza" }),
            ),
        ];
        let ghost = "00000000-0000-7000-8000-000000000000";
        for (path, body) in bodies {
            let response = post(&app, path, &viewer, &body).await;
            assert_error(&app, response, 403, "forbidden").await;
            let response = patch(&app, &format!("{path}/{ghost}"), &viewer, &json!({})).await;
            assert_error(&app, response, 403, "forbidden").await;
            let response = post(&app, path, &viewer, &json!("not an object")).await;
            assert_error(&app, response, 403, "forbidden").await;
            assert_eq!(
                get(&app, path, &viewer).await.status(),
                200,
                "{} {path}",
                app.engine
            );
        }
        assert_eq!(
            get(&app, "/settings", &viewer).await.status(),
            200,
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn master_data_requires_a_signed_in_user() {
    for app in engines().await {
        app.owner_token().await;
        for path in [
            "/categories",
            "/contacts",
            "/money-accounts",
            "/products",
            "/settings",
        ] {
            assert_error(&app, get(&app, path, "nope").await, 401, "unauthenticated").await;
            let response = app
                .client
                .get(app.url(&format!("/api/v1{path}")))
                .send()
                .await
                .unwrap();
            assert_error(&app, response, 401, "unauthenticated").await;
        }
    }
}

#[tokio::test]
async fn bookkeeper_can_create_product() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let product = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({
                "sku": " CAB-1 ",
                "name": " USB cable ",
                "kind": "resale",
                "unit": "pza",
            }),
        )
        .await;
        assert_eq!(product["sku"], "CAB-1");
        assert_eq!(product["name"], "USB cable");
        assert_eq!(product["kind"], "resale");
        assert_eq!(product["serial_tracked"], false);
        assert_eq!(product["unit"], "pza");
        assert_eq!(product["revenue_category_id"], Value::Null);
        assert_eq!(product["active"], true);
        assert_eq!(product["on_hand"], "0");
        assert_eq!(product["stock_value_base"], 0);
        let listed = list(&app, "/products", &token, "products").await;
        assert_eq!(listed, vec![product]);
    }
}

#[tokio::test]
async fn product_with_unknown_or_expense_revenue_category_is_rejected() {
    for app in engines().await {
        setup(&app, json!({})).await;
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let interest = category_id(&app, &token, "other_income", "Intereses ganados").await;
        let new_product = |category: &str, name: &str| json!({ "name": name, "kind": "resale", "unit": "pza", "revenue_category_id": category });
        for category in [
            "00000000-0000-7000-8000-000000000000",
            rent.as_str(),
            interest.as_str(),
        ] {
            let response = post(&app, "/products", &token, &new_product(category, "A")).await;
            assert_error(&app, response, 422, "validation_error").await;
        }
        let response = patch(
            &app,
            &format!("/categories/{sales}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(response.status(), 200, "{}", app.engine);
        let response = post(&app, "/products", &token, &new_product(&sales, "A")).await;
        assert_error(&app, response, 422, "validation_error").await;
        patch(
            &app,
            &format!("/categories/{sales}"),
            &token,
            &json!({ "active": true }),
        )
        .await;
        let product = created(
            &app,
            "/products",
            &token,
            "product",
            &new_product(&sales, "A"),
        )
        .await;
        assert_eq!(product["revenue_category_id"], sales);
        assert!(list(&app, "/products", &token, "products").await.len() == 1);

        let path = format!("/products/{}", id_of(&product));
        let response = patch(&app, &path, &token, &json!({ "revenue_category_id": rent })).await;
        assert_error(&app, response, 422, "validation_error").await;
        let response = patch(&app, &path, &token, &json!({ "revenue_category_id": null })).await;
        assert_eq!(response.status(), 200, "{}", app.engine);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["product"]["revenue_category_id"], Value::Null);
        let response = patch(
            &app,
            &path,
            &token,
            &json!({ "revenue_category_id": sales }),
        )
        .await;
        assert_eq!(response.status(), 200, "{}", app.engine);
        let response = patch(&app, &path, &token, &json!({ "name": "B" })).await;
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["product"]["revenue_category_id"], sales);
    }
}

#[tokio::test]
async fn service_products_cannot_be_serial_tracked() {
    for app in engines().await {
        let token = app.owner_token().await;
        let service = |serial: bool| json!({ "name": "Repair", "kind": "service", "unit": "h", "serial_tracked": serial });
        let response = post(&app, "/products", &token, &service(true)).await;
        assert_error(&app, response, 422, "validation_error").await;
        assert!(list(&app, "/products", &token, "products").await.is_empty());
        let plain = created(&app, "/products", &token, "product", &service(false)).await;
        assert_eq!(plain["serial_tracked"], false);
        let laptop = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "Laptop", "kind": "resale", "unit": "pza", "serial_tracked": true }),
        )
        .await;
        assert_eq!(laptop["serial_tracked"], true);
    }
}

#[tokio::test]
async fn only_owner_patches_settings() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let response = get(&app, "/settings", &viewer).await;
        let before: Value = response.json().await.unwrap();
        assert_eq!(before["business_name"], "Acme Supplies");
        assert_eq!(before["base_currency"], "MXN");
        assert_eq!(before["closed_through"], Value::Null);
        assert_eq!(before["serial_threshold"], 5_000_000);

        for token in [&bookkeeper, &viewer] {
            let response = patch(
                &app,
                "/settings",
                token,
                &json!({ "serial_threshold": null }),
            )
            .await;
            assert_error(&app, response, 403, "forbidden").await;
        }
        let unchanged: Value = get(&app, "/settings", &owner).await.json().await.unwrap();
        assert_eq!(unchanged, before);

        let response = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "serial_threshold": null }),
        )
        .await;
        assert_eq!(response.status(), 200, "{}", app.engine);
        let patched: Value = response.json().await.unwrap();
        assert_eq!(patched["serial_threshold"], Value::Null);
        assert_eq!(patched["business_name"], "Acme Supplies");
        let shown: Value = get(&app, "/settings", &bookkeeper)
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(shown["serial_threshold"], Value::Null);

        let renamed: Value = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "business_name": " New Name " }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["business_name"], "New Name");
        assert_eq!(
            renamed["serial_threshold"],
            Value::Null,
            "absent means no change"
        );

        let set: Value = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "serial_threshold": 250 }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(set["serial_threshold"], 250);
        assert_eq!(set["business_name"], "New Name");
        let same: Value = patch(&app, "/settings", &owner, &json!({}))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(same, set);
    }
}

#[tokio::test]
async fn settings_patch_rejects_bad_values() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let before: Value = get(&app, "/settings", &owner).await.json().await.unwrap();
        for body in [
            json!({ "serial_threshold": 0 }),
            json!({ "serial_threshold": -5 }),
            json!({ "serial_threshold": "10" }),
            json!({ "business_name": "   " }),
            json!({ "business_name": "x".repeat(201) }),
            json!({ "base_currency": "USD" }),
            json!({ "closed_through": "2027-01-31" }),
        ] {
            let response = patch(&app, "/settings", &owner, &body).await;
            assert_error(&app, response, 422, "validation_error").await;
        }
        let after: Value = get(&app, "/settings", &owner).await.json().await.unwrap();
        assert_eq!(after, before);
    }
}

#[tokio::test]
async fn categories_are_unique_per_level_and_can_be_renamed_and_deactivated() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let revenue = created(
            &app,
            "/categories",
            &token,
            "category",
            &json!({ "name": " Online ", "level": "revenue" }),
        )
        .await;
        assert_eq!(revenue["name"], "Online");
        assert_eq!(revenue["level"], "revenue");
        assert_eq!(revenue["active"], true);
        let other = created(
            &app,
            "/categories",
            &token,
            "category",
            &json!({ "name": "Online", "level": "other_income" }),
        )
        .await;
        let response = post(
            &app,
            "/categories",
            &token,
            &json!({ "name": "Online", "level": "revenue" }),
        )
        .await;
        assert_error(&app, response, 409, "name_taken").await;
        for body in [
            json!({ "name": "", "level": "revenue" }),
            json!({ "name": "x".repeat(201), "level": "revenue" }),
            json!({ "name": "A", "level": "bogus" }),
            json!({ "name": "A" }),
            json!({ "name": "A", "level": "revenue", "active": false }),
        ] {
            assert_error(
                &app,
                post(&app, "/categories", &token, &body).await,
                422,
                "validation_error",
            )
            .await;
        }

        let path = format!("/categories/{}", id_of(&revenue));
        let renamed: Value = patch(&app, &path, &token, &json!({ "name": "Web" }))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(renamed["category"]["name"], "Web");
        assert_eq!(renamed["category"]["active"], true);
        let off: Value = patch(&app, &path, &token, &json!({ "active": false }))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(off["category"]["active"], false);
        assert_eq!(off["category"]["name"], "Web");
        let same: Value = patch(&app, &path, &token, &json!({}))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(same, off);
        let other_path = format!("/categories/{}", id_of(&other));
        let response = patch(&app, &other_path, &token, &json!({ "name": "Web" })).await;
        assert_eq!(
            response.status(),
            200,
            "{}: the same name in another level",
            app.engine
        );
        let response = patch(&app, &path, &token, &json!({ "name": "Web" })).await;
        assert_eq!(
            response.status(),
            200,
            "{}: restating the current name",
            app.engine
        );

        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "level": "income_tax" })).await,
            422,
            "validation_error",
        )
        .await;
        let ghost = "/categories/00000000-0000-7000-8000-000000000000";
        assert_error(
            &app,
            patch(&app, ghost, &token, &json!({ "active": false })).await,
            404,
            "not_found",
        )
        .await;
        assert_error(
            &app,
            patch(&app, "/categories/nope", &token, &json!({})).await,
            422,
            "validation_error",
        )
        .await;
        assert_eq!(
            list(&app, "/categories", &token, "categories").await.len(),
            14
        );
    }
}

#[tokio::test]
async fn contacts_keep_their_kind_and_can_clear_the_tax_id() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let ana = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": " Ana ", "kind": "customer", "tax_id": " XAXX010101000 " }),
        )
        .await;
        assert_eq!(ana["name"], "Ana");
        assert_eq!(ana["tax_id"], "XAXX010101000");
        let blank = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Ana", "kind": "both", "tax_id": "  " }),
        )
        .await;
        assert_eq!(blank["tax_id"], Value::Null);
        let bare = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Luis", "kind": "supplier" }),
        )
        .await;
        assert_eq!(bare["tax_id"], Value::Null);
        for body in [
            json!({ "name": "A", "kind": "customer", "tax_id": "x".repeat(21) }),
            json!({ "name": " ", "kind": "customer" }),
            json!({ "name": "A", "kind": "vendor" }),
            json!({ "kind": "customer" }),
        ] {
            assert_error(
                &app,
                post(&app, "/contacts", &token, &body).await,
                422,
                "validation_error",
            )
            .await;
        }

        let path = format!("/contacts/{}", id_of(&ana));
        let kept: Value = patch(&app, &path, &token, &json!({ "name": "Ana Perez" }))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(kept["contact"]["tax_id"], "XAXX010101000");
        assert_eq!(kept["contact"]["kind"], "customer");
        let replaced: Value = patch(&app, &path, &token, &json!({ "tax_id": "PEPA800101AAA" }))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(replaced["contact"]["tax_id"], "PEPA800101AAA");
        let cleared: Value = patch(
            &app,
            &path,
            &token,
            &json!({ "tax_id": null, "active": false }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(cleared["contact"]["tax_id"], Value::Null);
        assert_eq!(cleared["contact"]["active"], false);
        assert_eq!(cleared["contact"]["name"], "Ana Perez");
        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "kind": "supplier" })).await,
            422,
            "validation_error",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "tax_id": "x".repeat(21) })).await,
            422,
            "validation_error",
        )
        .await;
        let ghost = "/contacts/00000000-0000-7000-8000-000000000000";
        assert_error(
            &app,
            patch(&app, ghost, &token, &json!({})).await,
            404,
            "not_found",
        )
        .await;
        assert_eq!(list(&app, "/contacts", &token, "contacts").await.len(), 3);
    }
}

#[tokio::test]
async fn money_accounts_have_unique_names_and_a_fixed_currency() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let cash = created(
            &app,
            "/money-accounts",
            &token,
            "money_account",
            &json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
        )
        .await;
        assert_eq!(cash["currency"], "MXN");
        assert_eq!(cash["balance"], 0);
        assert_eq!(cash["balance_base"], 0);
        let dollars = created(
            &app,
            "/money-accounts",
            &token,
            "money_account",
            &json!({ "name": "Dolares", "kind": "bank", "currency": " usd " }),
        )
        .await;
        assert_eq!(dollars["currency"], "USD");
        let response = post(
            &app,
            "/money-accounts",
            &token,
            &json!({ "name": "Caja", "kind": "bank", "currency": "USD" }),
        )
        .await;
        assert_error(&app, response, 409, "name_taken").await;
        for body in [
            json!({ "name": "A", "kind": "cash", "currency": "XXX" }),
            json!({ "name": "A", "kind": "cash", "currency": "" }),
            json!({ "name": "A", "kind": "wallet", "currency": "MXN" }),
            json!({ "name": "", "kind": "cash", "currency": "MXN" }),
        ] {
            assert_error(
                &app,
                post(&app, "/money-accounts", &token, &body).await,
                422,
                "validation_error",
            )
            .await;
        }

        let path = format!("/money-accounts/{}", id_of(&cash));
        let renamed: Value = patch(
            &app,
            &path,
            &token,
            &json!({ "name": "Caja chica", "active": false }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["money_account"]["name"], "Caja chica");
        assert_eq!(renamed["money_account"]["active"], false);
        assert_eq!(renamed["money_account"]["currency"], "MXN");
        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "name": "Dolares" })).await,
            409,
            "name_taken",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "currency": "USD" })).await,
            422,
            "validation_error",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &path, &token, &json!({ "kind": "bank" })).await,
            422,
            "validation_error",
        )
        .await;
        let ghost = "/money-accounts/00000000-0000-7000-8000-000000000000";
        assert_error(
            &app,
            patch(&app, ghost, &token, &json!({})).await,
            404,
            "not_found",
        )
        .await;
        assert_eq!(
            list(&app, "/money-accounts", &token, "money_accounts")
                .await
                .len(),
            2
        );
    }
}

async fn draft_operation(app: &TestApp, kind: OperationKind) -> (JournalEntry, Operation) {
    let owner = app
        .store()
        .list_users()
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.role == Role::Owner)
        .unwrap();
    let on = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    let line = |account: AccountRef, debit: i64, credit: i64| JournalLine {
        account,
        debit,
        credit,
        category_id: None,
    };
    let entry = JournalEntry::new(
        on,
        kind.key().to_owned(),
        vec![
            line(AccountRef::Money(Uuid::now_v7()), 100, 0),
            line(AccountRef::System(SystemAccount::Revenue), 0, 100),
        ],
    )
    .unwrap();
    let operation = Operation {
        id: Uuid::now_v7(),
        kind,
        date: on,
        contact_id: None,
        currency: Currency::parse("MXN").unwrap(),
        rate: None,
        memo: kind.key().to_owned(),
        status: OperationStatus::Active,
        related_id: None,
        cancels_id: None,
        journal_entry_id: entry.id,
        created_by: owner.id,
        created_at: Utc::now(),
    };
    (entry, operation)
}

async fn record_movements(app: &TestApp, movements: &[(&str, i64, i64)]) {
    let (entry, operation) = draft_operation(app, OperationKind::OwnerContribution).await;
    let rows: Vec<MoneyMovement> = movements
        .iter()
        .map(|(account, amount, amount_base)| MoneyMovement {
            id: Uuid::now_v7(),
            operation_id: operation.id,
            account_id: Uuid::parse_str(account).unwrap(),
            amount: *amount,
            amount_base: *amount_base,
        })
        .collect();
    let mut tx = app.store().begin().await.unwrap();
    tx.post_journal_entry(&entry).await.unwrap();
    tx.insert_operation(&operation).await.unwrap();
    tx.insert_money_movements(&rows).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn money_account_balances_sum_their_movements() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let mut ids = Vec::new();
        for (name, currency) in [("Dolares", "USD"), ("Caja", "MXN"), ("Reserva", "MXN")] {
            let account = created(
                &app,
                "/money-accounts",
                &token,
                "money_account",
                &json!({ "name": name, "kind": "bank", "currency": currency }),
            )
            .await;
            assert_eq!(account["balance"], 0);
            assert_eq!(account["balance_base"], 0);
            ids.push(id_of(&account));
        }
        record_movements(
            &app,
            &[
                (ids[0].as_str(), 100_000, 1_750_000),
                (ids[1].as_str(), 50_000, 50_000),
            ],
        )
        .await;
        record_movements(
            &app,
            &[
                (ids[0].as_str(), -25_000, -437_500),
                (ids[1].as_str(), 437_500, 437_500),
            ],
        )
        .await;

        let balances = |accounts: Vec<Value>| -> Vec<(i64, i64)> {
            accounts
                .iter()
                .map(|a| {
                    (
                        a["balance"].as_i64().unwrap(),
                        a["balance_base"].as_i64().unwrap(),
                    )
                })
                .collect()
        };
        let expected = [(75_000, 1_312_500), (487_500, 487_500), (0, 0)];
        let listed = list(&app, "/money-accounts", &token, "money_accounts").await;
        assert_eq!(balances(listed), expected, "{}", app.engine);

        let renamed: Value = patch(
            &app,
            &format!("/money-accounts/{}", ids[0]),
            &token,
            &json!({ "name": "Dolares banco" }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["money_account"]["balance"], 75_000);
        assert_eq!(renamed["money_account"]["balance_base"], 1_312_500);

        let viewer = app.viewer_token().await;
        let listed = list(&app, "/money-accounts", &viewer, "money_accounts").await;
        assert_eq!(balances(listed), expected, "{}", app.engine);
    }
}

fn uuid_of(row: &Value) -> Uuid {
    Uuid::parse_str(row["id"].as_str().unwrap()).unwrap()
}

fn layer(product: &Value, line_no: i32, quantity_milli: i64, cost: i64) -> InventoryLayer {
    InventoryLayer {
        id: Uuid::now_v7(),
        product_id: uuid_of(product),
        operation_id: Uuid::nil(),
        line_no,
        date: NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(),
        qty_in: Quantity::from_milli(quantity_milli),
        cost_in: cost,
        qty_remaining: Quantity::from_milli(quantity_milli),
        cost_remaining: cost,
        active: true,
    }
}

fn unit(product: &Value, serial: &str, cost: i64, status: SerialStatus) -> SerialItem {
    SerialItem {
        id: Uuid::now_v7(),
        product_id: uuid_of(product),
        serial: serial.to_owned(),
        cost,
        status,
    }
}

async fn record_stock(app: &TestApp, layers: Vec<InventoryLayer>, units: &[SerialItem]) {
    let (entry, operation) = draft_operation(app, OperationKind::Purchase).await;
    let mut tx = app.store().begin().await.unwrap();
    tx.post_journal_entry(&entry).await.unwrap();
    tx.insert_operation(&operation).await.unwrap();
    for layer in layers {
        tx.insert_layer(&InventoryLayer {
            operation_id: operation.id,
            ..layer
        })
        .await
        .unwrap();
    }
    for item in units {
        tx.insert_serial_item(item).await.unwrap();
    }
    tx.commit().await.unwrap();
}

fn stock_of(products: &[Value], product: &Value) -> (String, i64) {
    let row = products
        .iter()
        .find(|row| row["id"] == product["id"])
        .unwrap();
    (
        row["on_hand"].as_str().unwrap().to_owned(),
        row["stock_value_base"].as_i64().unwrap(),
    )
}

fn serials_of(body: &Value) -> Vec<(String, i64, String)> {
    body["serials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row.as_object().unwrap().len(), 4);
            assert!(Uuid::parse_str(row["id"].as_str().unwrap()).is_ok());
            (
                row["serial"].as_str().unwrap().to_owned(),
                row["cost"].as_i64().unwrap(),
                row["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn products_show_the_stock_their_layers_and_serial_units_hold() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let product = |name: &str, serial_tracked: bool| json!({ "name": name, "kind": "resale", "unit": "pza", "serial_tracked": serial_tracked });
        let bolts = created(
            &app,
            "/products",
            &token,
            "product",
            &product("Bolts", false),
        )
        .await;
        let washers = created(
            &app,
            "/products",
            &token,
            "product",
            &product("Washers", false),
        )
        .await;
        let laptops = created(
            &app,
            "/products",
            &token,
            "product",
            &product("Laptops", true),
        )
        .await;
        let idle = created(
            &app,
            "/products",
            &token,
            "product",
            &product("Idle", false),
        )
        .await;
        for product in [&bolts, &laptops] {
            assert_eq!(product["on_hand"], "0");
            assert_eq!(product["stock_value_base"], 0);
        }
        let products = list(&app, "/products", &token, "products").await;
        for product in [&bolts, &washers, &laptops, &idle] {
            assert_eq!(
                stock_of(&products, product),
                ("0".to_owned(), 0),
                "{}",
                app.engine
            );
        }

        let mut retired = layer(&bolts, 2, 9_000, 9_000);
        retired.active = false;
        let mut used_up = layer(&bolts, 3, 2_000, 2_000);
        used_up.qty_remaining = Quantity::ZERO;
        used_up.cost_remaining = 0;
        let sale_layer = layer(&bolts, 0, 3_000, 3_000);
        let sold_layer = sale_layer.id;
        record_stock(
            &app,
            vec![
                sale_layer,
                layer(&bolts, 1, 1_500, 1_250),
                retired,
                used_up,
                layer(&washers, 4, 125, 77),
            ],
            &[
                unit(&laptops, "LT-3", 300_000, SerialStatus::InStock),
                unit(&laptops, "LT-1", 100_000, SerialStatus::InStock),
                unit(&laptops, "LT-2", 200_000, SerialStatus::Sold),
                unit(&laptops, "LT-4", 400_000, SerialStatus::WrittenOff),
                unit(&laptops, "LT-5", 500_000, SerialStatus::Returned),
                unit(&laptops, "LT-6", 600_000, SerialStatus::Cancelled),
            ],
        )
        .await;

        let expected = |bolts_stock: (&str, i64), laptops_stock: (&str, i64)| {
            [
                (&bolts, (bolts_stock.0.to_owned(), bolts_stock.1)),
                (&washers, ("0.125".to_owned(), 77)),
                (&laptops, (laptops_stock.0.to_owned(), laptops_stock.1)),
                (&idle, ("0".to_owned(), 0)),
            ]
        };
        for token in [token.clone(), app.viewer_token().await] {
            let products = list(&app, "/products", &token, "products").await;
            for (product, stock) in expected(("4.5", 4_250), ("2", 400_000)) {
                assert_eq!(stock_of(&products, product), stock, "{}", app.engine);
            }
        }

        let renamed: Value = patch(
            &app,
            &format!("/products/{}", id_of(&bolts)),
            &token,
            &json!({ "name": "Bolts v2" }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["product"]["on_hand"], "4.5");
        assert_eq!(renamed["product"]["stock_value_base"], 4_250);
        let renamed: Value = patch(
            &app,
            &format!("/products/{}", id_of(&idle)),
            &token,
            &json!({ "active": false }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["product"]["on_hand"], "0");

        let mut tx = app.store().begin().await.unwrap();
        tx.lock_products(&[uuid_of(&bolts), uuid_of(&laptops)])
            .await
            .unwrap();
        tx.update_layer(sold_layer, Quantity::from_milli(500), 500, true)
            .await
            .unwrap();
        let sold = tx
            .serial_items(uuid_of(&laptops), &["LT-1".to_owned()])
            .await
            .unwrap();
        tx.set_serial_status(sold[0].id, SerialStatus::Sold, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let products = list(&app, "/products", &token, "products").await;
        for (product, stock) in expected(("2", 1_750), ("1", 300_000)) {
            assert_eq!(stock_of(&products, product), stock, "{}", app.engine);
        }
    }
}

#[tokio::test]
async fn serials_are_listed_by_serial_and_filtered_by_status() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let laptops = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "Laptops", "kind": "resale", "unit": "pza", "serial_tracked": true }),
        )
        .await;
        let bolts = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "Bolts", "kind": "resale", "unit": "pza" }),
        )
        .await;
        let path = format!("/products/{}/serials", id_of(&laptops));
        let body: Value = get(&app, &path, &token).await.json().await.unwrap();
        assert_eq!(body, json!({ "serials": [] }), "{}", app.engine);

        record_stock(
            &app,
            Vec::new(),
            &[
                unit(&laptops, "LT-3", 300_000, SerialStatus::InStock),
                unit(&laptops, "LT-10", 1_000_000, SerialStatus::WrittenOff),
                unit(&laptops, "LT-1", 100_000, SerialStatus::InStock),
                unit(&laptops, "LT-2", 200_000, SerialStatus::Sold),
                unit(&laptops, "lt-0", 50_000, SerialStatus::Returned),
                unit(&laptops, "LT-9", 900_000, SerialStatus::Cancelled),
            ],
        )
        .await;
        let row =
            |serial: &str, cost: i64, status: &str| (serial.to_owned(), cost, status.to_owned());
        let everything = vec![
            row("LT-1", 100_000, "in_stock"),
            row("LT-10", 1_000_000, "written_off"),
            row("LT-2", 200_000, "sold"),
            row("LT-3", 300_000, "in_stock"),
            row("LT-9", 900_000, "cancelled"),
            row("lt-0", 50_000, "returned"),
        ];
        for token in [token.clone(), app.viewer_token().await] {
            let body: Value = get(&app, &path, &token).await.json().await.unwrap();
            assert_eq!(serials_of(&body), everything, "{}", app.engine);
        }
        for (status, expected) in [
            (
                "in_stock",
                vec![everything[0].clone(), everything[3].clone()],
            ),
            ("sold", vec![everything[2].clone()]),
            ("returned", vec![everything[5].clone()]),
            ("written_off", vec![everything[1].clone()]),
            ("cancelled", vec![everything[4].clone()]),
        ] {
            let body: Value = get(&app, &format!("{path}?status={status}"), &token)
                .await
                .json()
                .await
                .unwrap();
            assert_eq!(serials_of(&body), expected, "{status} on {}", app.engine);
        }

        let body: Value = get(
            &app,
            &format!("/products/{}/serials", id_of(&bolts)),
            &token,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(
            body,
            json!({ "serials": [] }),
            "a product that is not serial tracked"
        );

        for bad in [
            "?status=lost",
            "?status=",
            "?status=In_Stock",
            "?state=sold",
            "?status=sold&limit=1",
        ] {
            assert_error(
                &app,
                get(&app, &format!("{path}{bad}"), &token).await,
                422,
                "validation_error",
            )
            .await;
        }
        assert_error(
            &app,
            get(&app, "/products/not-a-uuid/serials", &token).await,
            422,
            "validation_error",
        )
        .await;
        assert_error(
            &app,
            get(
                &app,
                "/products/00000000-0000-7000-8000-000000000000/serials",
                &token,
            )
            .await,
            404,
            "not_found",
        )
        .await;
        let anonymous = app
            .client
            .get(app.url(&format!("/api/v1{path}")))
            .send()
            .await
            .unwrap();
        assert_error(&app, anonymous, 401, "unauthenticated").await;
    }
}

#[tokio::test]
async fn products_have_unique_skus_and_fixed_kind_unit_and_tracking() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let body = |sku: &str, name: &str| json!({ "sku": sku, "name": name, "kind": "resale", "unit": "pza" });
        let first = created(&app, "/products", &token, "product", &body("A-1", "First")).await;
        let second = created(&app, "/products", &token, "product", &body("A-2", "Second")).await;
        let bare = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "No sku", "kind": "raw_material", "unit": "m" }),
        )
        .await;
        let also_bare = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "No sku either", "kind": "finished_good", "unit": "kg" }),
        )
        .await;
        assert_eq!(bare["sku"], Value::Null);
        assert_eq!(also_bare["sku"], Value::Null);
        assert_error(
            &app,
            post(&app, "/products", &token, &body("A-1", "Third")).await,
            409,
            "sku_taken",
        )
        .await;
        for bad in [
            json!({ "sku": "", "name": "A", "kind": "resale", "unit": "pza" }),
            json!({ "sku": "x".repeat(65), "name": "A", "kind": "resale", "unit": "pza" }),
            json!({ "name": "A", "kind": "resale", "unit": "" }),
            json!({ "name": "A", "kind": "resale", "unit": "x".repeat(17) }),
            json!({ "name": "A", "kind": "gadget", "unit": "pza" }),
            json!({ "name": "", "kind": "resale", "unit": "pza" }),
            json!({ "name": "A", "kind": "resale" }),
        ] {
            assert_error(
                &app,
                post(&app, "/products", &token, &bad).await,
                422,
                "validation_error",
            )
            .await;
        }

        let path = format!("/products/{}", id_of(&first));
        let renamed: Value = patch(
            &app,
            &path,
            &token,
            &json!({ "name": "First v2", "sku": "A-3" }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(renamed["product"]["name"], "First v2");
        assert_eq!(renamed["product"]["sku"], "A-3");
        let reused = created(
            &app,
            "/products",
            &token,
            "product",
            &body("A-1", "Reuses a freed SKU"),
        )
        .await;
        assert_eq!(reused["sku"], "A-1");
        let cleared: Value = patch(
            &app,
            &path,
            &token,
            &json!({ "sku": null, "active": false }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(cleared["product"]["sku"], Value::Null);
        assert_eq!(cleared["product"]["active"], false);
        let second_path = format!("/products/{}", id_of(&second));
        assert_error(
            &app,
            patch(&app, &second_path, &token, &json!({ "sku": "A-1" })).await,
            409,
            "sku_taken",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &second_path, &token, &json!({ "sku": "" })).await,
            422,
            "validation_error",
        )
        .await;
        for fixed in [
            json!({ "kind": "service" }),
            json!({ "unit": "kg" }),
            json!({ "serial_tracked": true }),
        ] {
            assert_error(
                &app,
                patch(&app, &second_path, &token, &fixed).await,
                422,
                "validation_error",
            )
            .await;
        }
        let ghost = "/products/00000000-0000-7000-8000-000000000000";
        assert_error(
            &app,
            patch(&app, ghost, &token, &json!({})).await,
            404,
            "not_found",
        )
        .await;
        assert_eq!(list(&app, "/products", &token, "products").await.len(), 5);
    }
}

#[tokio::test]
async fn create_product_with_other_case_sku_409() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let body = |sku: Value, name: &str| json!({ "sku": sku, "name": name, "kind": "resale", "unit": "pza" });
        created(
            &app,
            "/products",
            &token,
            "product",
            &body(json!("ABC-1"), "Cable USB"),
        )
        .await;
        let other = created(
            &app,
            "/products",
            &token,
            "product",
            &body(json!("ABC-2"), "Wire"),
        )
        .await;
        let other_path = format!("/products/{}", id_of(&other));

        assert_error(
            &app,
            post(&app, "/products", &token, &body(json!("abc-1"), "New")).await,
            409,
            "sku_taken",
        )
        .await;
        assert_error(
            &app,
            post(&app, "/products", &token, &body(json!(" aBc-1 "), "New")).await,
            409,
            "sku_taken",
        )
        .await;
        assert_error(
            &app,
            post(&app, "/products", &token, &body(json!("NEW"), "CABLE usb")).await,
            409,
            "name_taken",
        )
        .await;
        assert_error(
            &app,
            post(&app, "/products", &token, &body(Value::Null, " cable USB ")).await,
            409,
            "name_taken",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &other_path, &token, &json!({ "sku": "Abc-1" })).await,
            409,
            "sku_taken",
        )
        .await;
        assert_error(
            &app,
            patch(&app, &other_path, &token, &json!({ "name": "CABLE USB" })).await,
            409,
            "name_taken",
        )
        .await;

        let recased: Value = patch(
            &app,
            &other_path,
            &token,
            &json!({ "name": "WIRE", "sku": "abc-2" }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(recased["product"]["name"], "WIRE");
        assert_eq!(recased["product"]["sku"], "abc-2");
        assert_eq!(list(&app, "/products", &token, "products").await.len(), 2);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_master_data_routes() {
    for app in engines().await {
        let document: Value = app
            .client
            .get(app.url("/api/v1/openapi.json"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let paths = &document["paths"];
        for (path, methods) in [
            ("/api/v1/categories", vec!["get", "post"]),
            ("/api/v1/categories/{id}", vec!["patch"]),
            ("/api/v1/contacts", vec!["get", "post"]),
            ("/api/v1/contacts/{id}", vec!["patch"]),
            ("/api/v1/money-accounts", vec!["get", "post"]),
            ("/api/v1/money-accounts/{id}", vec!["patch"]),
            ("/api/v1/products", vec!["get", "post"]),
            ("/api/v1/products/{id}", vec!["patch"]),
            ("/api/v1/products/{id}/serials", vec!["get"]),
            ("/api/v1/settings", vec!["get", "patch"]),
        ] {
            for method in methods {
                let operation = &paths[path][method];
                assert!(operation.is_object(), "{method} {path}");
                assert!(
                    operation["description"]
                        .as_str()
                        .is_some_and(|d| !d.is_empty())
                        || operation["summary"].as_str().is_some()
                );
                assert_eq!(operation["security"], json!([{ "bearer": [] }]));
            }
        }
        let parameters = paths["/api/v1/products/{id}/serials"]["get"]["parameters"]
            .as_array()
            .unwrap();
        for (name, place) in [("id", "path"), ("status", "query")] {
            assert!(
                parameters
                    .iter()
                    .any(|p| p["name"] == name && p["in"] == place),
                "{parameters:?}"
            );
        }
        let locale = &document["components"]["schemas"]["Locale"];
        assert_eq!(locale["enum"], json!(["es", "en"]));
        let threshold = &document["components"]["schemas"]["UpdateSettingsRequest"]["properties"]["serial_threshold"];
        assert!(threshold.to_string().contains("null"), "{threshold}");
    }
}

#[tokio::test]
async fn control_characters_are_rejected_in_text_fields() {
    for app in engines().await {
        for bad in ["bad\u{0}text", "bad\ntext"] {
            for field in ["business_name", "display_name"] {
                let response = post(&app, "/setup", "", &setup_body(json!({ field: bad }))).await;
                assert_error(&app, response, 422, "validation_error").await;
            }
        }
        let owner = app.owner_token().await;
        let category = created(
            &app,
            "/categories",
            &owner,
            "category",
            &json!({ "name": "Extra", "level": "revenue" }),
        )
        .await;
        let contact = created(
            &app,
            "/contacts",
            &owner,
            "contact",
            &json!({ "name": "Ana", "kind": "customer" }),
        )
        .await;
        let account = created(
            &app,
            "/money-accounts",
            &owner,
            "money_account",
            &json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
        )
        .await;
        let product = created(
            &app,
            "/products",
            &owner,
            "product",
            &json!({ "name": "Cable", "kind": "resale", "unit": "pza" }),
        )
        .await;
        let settings: Value = get(&app, "/settings", &owner).await.json().await.unwrap();

        let bad = "bad\u{0}text";
        let creates = [
            ("/categories", json!({ "name": bad, "level": "revenue" })),
            ("/contacts", json!({ "name": bad, "kind": "customer" })),
            (
                "/contacts",
                json!({ "name": "Luis", "kind": "customer", "tax_id": bad }),
            ),
            (
                "/money-accounts",
                json!({ "name": bad, "kind": "cash", "currency": "MXN" }),
            ),
            (
                "/products",
                json!({ "name": bad, "kind": "resale", "unit": "pza" }),
            ),
            (
                "/products",
                json!({ "sku": bad, "name": "Wire", "kind": "resale", "unit": "pza" }),
            ),
            (
                "/products",
                json!({ "name": "Wire", "kind": "resale", "unit": bad }),
            ),
            (
                "/users",
                json!({ "username": "maria", "display_name": bad, "password": "another good password", "role": "viewer" }),
            ),
        ];
        for (path, body) in creates {
            assert_error(
                &app,
                post(&app, path, &owner, &body).await,
                422,
                "validation_error",
            )
            .await;
        }
        let patches = [
            (
                format!("/categories/{}", id_of(&category)),
                json!({ "name": bad }),
            ),
            (
                format!("/contacts/{}", id_of(&contact)),
                json!({ "name": bad }),
            ),
            (
                format!("/contacts/{}", id_of(&contact)),
                json!({ "tax_id": bad }),
            ),
            (
                format!("/money-accounts/{}", id_of(&account)),
                json!({ "name": bad }),
            ),
            (
                format!("/products/{}", id_of(&product)),
                json!({ "name": bad }),
            ),
            (
                format!("/products/{}", id_of(&product)),
                json!({ "sku": bad }),
            ),
            ("/settings".to_owned(), json!({ "business_name": bad })),
        ];
        for (path, body) in patches {
            assert_error(
                &app,
                patch(&app, &path, &owner, &body).await,
                422,
                "validation_error",
            )
            .await;
        }

        assert_eq!(
            list(&app, "/categories", &owner, "categories").await.len(),
            13
        );
        assert_eq!(
            list(&app, "/contacts", &owner, "contacts").await,
            vec![contact]
        );
        assert_eq!(
            list(&app, "/money-accounts", &owner, "money_accounts").await,
            vec![account]
        );
        assert_eq!(
            list(&app, "/products", &owner, "products").await,
            vec![product]
        );
        assert_eq!(list(&app, "/users", &owner, "users").await.len(), 1);
        let after: Value = get(&app, "/settings", &owner).await.json().await.unwrap();
        assert_eq!(after, settings);

        let login = post(
            &app,
            "/auth/login",
            "",
            &json!({ "username": "dan\u{0}iel", "password": "correct horse battery" }),
        )
        .await;
        assert_error(&app, login, 401, "invalid_credentials").await;
    }
}
