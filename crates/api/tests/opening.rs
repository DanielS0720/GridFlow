mod common;

use common::{
    TestApp, account, assert_error, created, engines, get, net, operation_id, operations, patch,
    post, product, serial_statuses, stock,
};
use std::time::Duration;

use serde_json::{Value, json};

struct Books {
    cash: String,
    dollars: String,
    cable: String,
    phone: String,
    customer: String,
    supplier: String,
}

async fn contact(app: &TestApp, token: &str, name: &str) -> String {
    let body = json!({ "name": name, "kind": "both" });
    let contact = created(app, "/contacts", token, "contact", &body).await;
    contact["id"].as_str().unwrap().to_owned()
}

async fn service(app: &TestApp, token: &str) -> String {
    let body = json!({ "name": "Repair", "kind": "service", "unit": "hr" });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

async fn books(app: &TestApp, token: &str) -> Books {
    Books {
        cash: account(app, token, "Caja", "MXN").await,
        dollars: account(app, token, "Dollars", "USD").await,
        cable: product(app, token, "Cable", false).await,
        phone: product(app, token, "Phone", true).await,
        customer: contact(app, token, "Cliente").await,
        supplier: contact(app, token, "Proveedor").await,
    }
}

fn full(books: &Books, date: &str, serials: [&str; 2]) -> Value {
    json!({
        "date": date,
        "money": [
            { "money_account_id": books.cash, "amount": 1_500_000 },
            { "money_account_id": books.dollars, "amount": 10_000, "rate": "17.5" },
        ],
        "inventory": [
            { "product_id": books.cable, "quantity": "10", "cost_base": 250_000 },
            {
                "product_id": books.phone,
                "quantity": "2",
                "cost_base": 2_450_000,
                "serials": [
                    { "serial": serials[0], "cost_base": 1_200_000 },
                    { "serial": serials[1], "cost_base": 1_250_000 },
                ],
            },
        ],
        "receivables": [
            { "contact_id": books.customer, "currency": "MXN", "amount": 116_000, "vat_pending_base": 16_000, "due_date": "2023-04-30" },
            { "contact_id": books.customer, "currency": "USD", "amount": 1_000, "rate": "18", "vat_pending_base": 0, "due_date": "2023-01-31" },
        ],
        "payables": [
            { "contact_id": books.supplier, "currency": "MXN", "amount": 232_000, "vat_pending_base": 32_000 },
        ],
        "assets": [
            { "name": "Van", "category": "vehicle", "cost_base": 30_000_000, "in_service_date": "2020-04-01", "accumulated_base": 7_500_000 },
        ],
    })
}

fn cash_only(books: &Books, date: &str, amount: i64) -> Value {
    json!({ "date": date, "money": [{ "money_account_id": books.cash, "amount": amount }] })
}

async fn open(app: &TestApp, token: &str, body: &Value) -> Value {
    let (status, mut response) = post(app, "/opening", token, body).await;
    assert_eq!(status, 201, "{}: {response}", app.engine);
    assert_eq!(response["warnings"], json!([]));
    response["operation"].take()
}

fn sale(product_id: &str, date: &str) -> Value {
    json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": "1", "unit_price": 80_000, "tax": "exempt" }],
    })
}

fn money_line(operation: &Value, account_id: &str) -> i64 {
    operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|line| line["money_account_id"] == account_id)
        .map(|line| line["debit"].as_i64().unwrap() - line["credit"].as_i64().unwrap())
        .sum()
}

async fn items(app: &TestApp, token: &str, kind: &str) -> Vec<(String, i64, i64, i64, i64, bool)> {
    let (status, body) = get(app, &format!("/open-items?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let mut found: Vec<(String, i64, i64, i64, i64, bool)> = body["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["currency"].as_str().unwrap().to_owned(),
                item["original"].as_i64().unwrap(),
                item["outstanding"].as_i64().unwrap(),
                item["outstanding_base"].as_i64().unwrap(),
                item["vat_pending_base"].as_i64().unwrap(),
                item["active"].as_bool().unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

async fn balance(app: &TestApp, token: &str, account_id: &str) -> (i64, i64) {
    let (_, body) = get(app, "/money-accounts", token).await;
    let found = body["money_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == account_id)
        .unwrap()
        .clone();
    (
        found["balance"].as_i64().unwrap(),
        found["balance_base"].as_i64().unwrap(),
    )
}

async fn assets(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/fixed-assets", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["fixed_assets"].as_array().unwrap().clone()
}

async fn layers(app: &TestApp, operation: &Value) -> Vec<(i32, String, i64, String, i64, bool)> {
    let mut tx = app.store().begin().await.unwrap();
    tx.layers_for_operation(operation_id(operation))
        .await
        .unwrap()
        .into_iter()
        .map(|layer| {
            (
                layer.line_no,
                layer.qty_in.to_string(),
                layer.cost_in,
                layer.qty_remaining.to_string(),
                layer.cost_remaining,
                layer.active,
            )
        })
        .collect()
}

async fn snapshot(app: &TestApp, token: &str) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    let (_, products) = get(app, "/products", token).await;
    let (_, receivables) = get(app, "/open-items?kind=receivable", token).await;
    let (_, payables) = get(app, "/open-items?kind=payable", token).await;
    let (_, assets) = get(app, "/fixed-assets", token).await;
    json!({
        "operations": operations,
        "accounts": accounts,
        "products": products,
        "receivables": receivables,
        "payables": payables,
        "assets": assets,
    })
}

async fn refused(app: &TestApp, token: &str, body: &Value, status: u16, code: &str) {
    let before = snapshot(app, token).await;
    assert_error(app, post(app, "/opening", token, body).await, status, code);
    assert_eq!(snapshot(app, token).await, before, "{}: {body}", app.engine);
}

async fn cancel(app: &TestApp, token: &str, operation: &Value) -> (u16, Value) {
    let path = format!("/operations/{}/cancel", operation["id"].as_str().unwrap());
    post(app, &path, token, &json!({ "date": "2023-06-01" })).await
}

async fn close(app: &TestApp, token: &str, through: &str) -> (u16, Value) {
    post(app, "/periods/close", token, &json!({ "through": through })).await
}

#[tokio::test]
async fn opening_loads_all_balances() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let opening = open(&app, &token, &full(&books, "2023-03-31", ["SN-1", "SN-2"])).await;

        assert_eq!(opening["kind"], "opening", "{}", app.engine);
        assert_eq!(opening["date"], "2023-03-31");
        assert_eq!(opening["currency"], "MXN");
        assert_eq!(opening["status"], "active");
        assert_eq!(opening["contact_id"], Value::Null);
        assert_eq!(money_line(&opening, &books.cash), 1_500_000);
        assert_eq!(money_line(&opening, &books.dollars), 175_000);
        assert_eq!(net(&opening, "inventory"), 2_700_000);
        assert_eq!(net(&opening, "accounts_receivable"), 134_000);
        assert_eq!(net(&opening, "vat_output_pending"), -16_000);
        assert_eq!(net(&opening, "accounts_payable"), -232_000);
        assert_eq!(net(&opening, "vat_input_pending"), 32_000);
        assert_eq!(net(&opening, "fixed_assets"), 30_000_000);
        assert_eq!(net(&opening, "accumulated_depreciation"), -7_500_000);
        assert_eq!(net(&opening, "opening_balance_equity"), -26_793_000);
        let lines = opening["entry"]["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 10);
        let debit: i64 = lines.iter().map(|l| l["debit"].as_i64().unwrap()).sum();
        let credit: i64 = lines.iter().map(|l| l["credit"].as_i64().unwrap()).sum();
        assert_eq!((debit, credit), (34_541_000, 34_541_000));

        let rows = opening["lines"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["product_id"], books.cable.as_str());
        assert_eq!(rows[0]["quantity"], "10");
        assert_eq!(rows[0]["subtotal_base"], 250_000);
        assert_eq!(rows[1]["product_id"], books.phone.as_str());
        assert_eq!(rows[1]["subtotal_base"], 2_450_000);
        assert_eq!(rows[2]["description"], "Van");
        assert_eq!(rows[2]["subtotal_base"], 30_000_000);
        let movements = opening["movements"].as_array().unwrap();
        assert_eq!(movements.len(), 2);

        assert_eq!(
            stock(&app, &token, &books.cable).await,
            ("10".into(), 250_000)
        );
        assert_eq!(
            stock(&app, &token, &books.phone).await,
            ("2".into(), 2_450_000)
        );
        assert_eq!(
            layers(&app, &opening).await,
            vec![(0, "10".into(), 250_000, "10".into(), 250_000, true)]
        );
        let mut units = serial_statuses(&app, &token, &books.phone).await;
        units.sort();
        assert_eq!(
            units,
            vec![
                ("SN-1".into(), "in_stock".into()),
                ("SN-2".into(), "in_stock".into())
            ]
        );
        let (_, serials) = get(&app, &format!("/products/{}/serials", books.phone), &token).await;
        let mut costs: Vec<i64> = serials["serials"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["cost"].as_i64().unwrap())
            .collect();
        costs.sort_unstable();
        assert_eq!(costs, vec![1_200_000, 1_250_000]);

        assert_eq!(
            items(&app, &token, "receivable").await,
            vec![
                ("MXN".into(), 116_000, 116_000, 116_000, 16_000, true),
                ("USD".into(), 1_000, 1_000, 18_000, 0, true),
            ]
        );
        assert_eq!(
            items(&app, &token, "payable").await,
            vec![("MXN".into(), 232_000, 232_000, 232_000, 32_000, true)]
        );
        let (_, receivables) = get(&app, "/open-items?kind=receivable", &token).await;
        let mut due: Vec<(String, String)> = Vec::new();
        for item in receivables["open_items"].as_array().unwrap() {
            assert_eq!(item["operation_id"], opening["id"]);
            assert_eq!(item["contact_id"], books.customer.as_str());
            due.push((
                item["currency"].as_str().unwrap().to_owned(),
                item["due_date"].as_str().unwrap().to_owned(),
            ));
        }
        due.sort();
        assert_eq!(
            due,
            vec![
                ("MXN".into(), "2023-04-30".into()),
                ("USD".into(), "2023-01-31".into())
            ],
            "{}: an overdue balance keeps its due date",
            app.engine
        );
        assert_eq!(
            balance(&app, &token, &books.cash).await,
            (1_500_000, 1_500_000)
        );
        assert_eq!(
            balance(&app, &token, &books.dollars).await,
            (10_000, 175_000)
        );

        let loaded = assets(&app, &token).await;
        assert_eq!(loaded.len(), 1);
        let van = &loaded[0];
        assert_eq!(van["name"], "Van");
        assert_eq!(van["category"], "vehicle");
        assert_eq!(van["operation_id"], opening["id"]);
        assert_eq!(van["annual_rate_bp"], 2500);
        assert_eq!(van["in_service_date"], "2020-04-01");
        assert_eq!(van["depreciated_through"], "2023-03-31");
        assert_eq!(van["accumulated_base"], 7_500_000);
        assert_eq!(van["book_value_base"], 22_500_000);
        assert_eq!(van["status"], "active");
        assert_eq!(rows[2]["fixed_asset_id"], van["id"]);

        let (status, closed) = close(&app, &token, "2023-04-30").await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        let ids = closed["depreciation_operations"].as_array().unwrap();
        assert_eq!(ids.len(), 1);
        let (_, depreciation) = get(
            &app,
            &format!("/operations/{}", ids[0].as_str().unwrap()),
            &token,
        )
        .await;
        let depreciation = &depreciation["operation"];
        assert_eq!(depreciation["date"], "2023-04-30");
        assert_eq!(depreciation["related_id"], opening["id"]);
        assert_eq!(net(depreciation, "depreciation"), 625_000);
        assert_eq!(assets(&app, &token).await[0]["accumulated_base"], 8_125_000);
        assert_error(
            &app,
            cancel(&app, &token, &opening).await,
            409,
            "has_dependents",
        );
    }
}

#[tokio::test]
async fn equity_takes_whichever_side_balances() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let body = json!({
            "date": "2023-01-01",
            "payables": [{ "contact_id": books.supplier, "currency": "USD", "amount": 2_000, "rate": "17.25", "vat_pending_base": 4_000 }],
        });
        let opening = open(&app, &token, &body).await;
        assert_eq!(net(&opening, "accounts_payable"), -34_500, "{}", app.engine);
        assert_eq!(net(&opening, "vat_input_pending"), 4_000);
        assert_eq!(net(&opening, "opening_balance_equity"), 30_500);
        assert_eq!(opening["entry"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(opening["lines"], json!([]));
        assert_eq!(
            items(&app, &token, "payable").await,
            vec![("USD".into(), 2_000, 2_000, 34_500, 4_000, true)]
        );
    }
}

#[tokio::test]
async fn second_opening_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        open(&app, &token, &cash_only(&books, "2023-03-31", 100)).await;
        for date in ["2023-03-31", "2023-01-01", "2023-05-01"] {
            let body = cash_only(&books, date, 200);
            refused(&app, &token, &body, 409, "opening_exists").await;
            let (_, error) = post(&app, "/opening", &token, &body).await;
            assert_eq!(error["message"], "an opening balance already exists");
        }
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        assert_eq!(balance(&app, &token, &books.cash).await, (100, 100));
    }
}

#[tokio::test]
async fn opening_after_a_sale_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let repair = service(&app, &token).await;
        let sold = created(
            &app,
            "/sales",
            &token,
            "operation",
            &sale(&repair, "2023-04-10"),
        )
        .await;
        let body = cash_only(&books, "2023-03-31", 500);
        refused(&app, &token, &body, 409, "opening_exists").await;
        let (_, error) = post(&app, "/opening", &token, &body).await;
        assert_eq!(
            error["message"], "the opening must come before any other operation",
            "{}",
            app.engine
        );

        let (status, response) = cancel(&app, &token, &sold).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let opening = open(&app, &token, &body).await;
        assert_eq!(opening["kind"], "opening");
        assert_eq!(balance(&app, &token, &books.cash).await, (500, 500));
    }
}

#[tokio::test]
async fn operation_before_opening_date_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let repair = service(&app, &token).await;
        open(&app, &token, &cash_only(&books, "2023-03-31", 100)).await;
        for date in ["2023-03-30", "2022-12-31"] {
            assert_error(
                &app,
                post(&app, "/sales", &token, &sale(&repair, date)).await,
                422,
                "validation_error",
            );
        }
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        let (status, body) = post(&app, "/sales", &token, &sale(&repair, "2023-03-31")).await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
    }
}

#[tokio::test]
async fn redo_opening_before_other_operations() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let first = open(&app, &token, &full(&books, "2023-03-31", ["SN-1", "SN-2"])).await;

        let (status, mut response) = cancel(&app, &token, &first).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let cancellation = response["operation"].take();
        assert_eq!(cancellation["kind"], "cancellation");
        assert_eq!(cancellation["cancels_id"], first["id"]);
        assert_eq!(cancellation["date"], "2023-03-31");
        assert_eq!(net(&cancellation, "opening_balance_equity"), 26_793_000);
        assert_eq!(net(&cancellation, "fixed_assets"), -30_000_000);
        assert_eq!(cancellation["movements"].as_array().unwrap().len(), 2);

        assert_eq!(assets(&app, &token).await[0]["status"], "cancelled");
        assert_eq!(
            layers(&app, &first).await,
            vec![(0, "10".into(), 250_000, "10".into(), 250_000, false)]
        );
        assert_eq!(stock(&app, &token, &books.cable).await, ("0".into(), 0));
        assert_eq!(stock(&app, &token, &books.phone).await, ("0".into(), 0));
        let mut units = serial_statuses(&app, &token, &books.phone).await;
        units.sort();
        assert_eq!(
            units,
            vec![
                ("SN-1".into(), "cancelled".into()),
                ("SN-2".into(), "cancelled".into())
            ]
        );
        assert_eq!(
            items(&app, &token, "receivable").await,
            vec![
                ("MXN".into(), 116_000, 0, 0, 0, false),
                ("USD".into(), 1_000, 0, 0, 0, false),
            ]
        );
        assert_eq!(
            items(&app, &token, "payable").await,
            vec![("MXN".into(), 232_000, 0, 0, 0, false)]
        );
        assert_eq!(balance(&app, &token, &books.cash).await, (0, 0));
        assert_eq!(balance(&app, &token, &books.dollars).await, (0, 0));

        let second = open(&app, &token, &full(&books, "2023-02-28", ["SN-1", "SN-2"])).await;
        assert_eq!(second["date"], "2023-02-28", "{}", app.engine);
        assert_eq!(
            stock(&app, &token, &books.cable).await,
            ("10".into(), 250_000)
        );
        assert_eq!(
            stock(&app, &token, &books.phone).await,
            ("2".into(), 2_450_000)
        );
        assert_eq!(
            balance(&app, &token, &books.cash).await,
            (1_500_000, 1_500_000)
        );
        let mut units = serial_statuses(&app, &token, &books.phone).await;
        units.sort();
        assert_eq!(
            units,
            vec![
                ("SN-1".into(), "cancelled".into()),
                ("SN-1".into(), "in_stock".into()),
                ("SN-2".into(), "cancelled".into()),
                ("SN-2".into(), "in_stock".into())
            ]
        );
        let loaded = assets(&app, &token).await;
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1]["status"], "active");
        assert_eq!(loaded[1]["depreciated_through"], "2023-02-28");
        assert_error(
            &app,
            post(
                &app,
                "/opening",
                &token,
                &cash_only(&books, "2023-02-28", 1),
            )
            .await,
            409,
            "opening_exists",
        );
    }
}

#[tokio::test]
async fn concurrent_openings_record_one() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let repair = service(&app, &token).await;
        let (one, two) = (
            cash_only(&books, "2023-03-31", 100),
            cash_only(&books, "2023-03-31", 200),
        );
        let (first, second) = tokio::join!(
            post(&app, "/opening", &token, &one),
            post(&app, "/opening", &token, &two)
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [201, 409], "{}: {first:?} {second:?}", app.engine);
        let loser = if first.0 == 409 { &first.1 } else { &second.1 };
        assert_eq!(loser["code"], "opening_exists");
        let all = operations(&app, &token).await;
        assert_eq!(all.len(), 1, "{}", app.engine);
        let (amount, _) = balance(&app, &token, &books.cash).await;
        assert!(matches!(amount, 100 | 200), "{}: {amount}", app.engine);

        let (status, response) = cancel(&app, &token, &all[0]).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let (three, early) = (
            cash_only(&books, "2023-03-31", 300),
            sale(&repair, "2023-03-01"),
        );
        let (opened, sold) = tokio::join!(
            post(&app, "/opening", &token, &three),
            post(&app, "/sales", &token, &early)
        );
        match (opened.0, sold.0) {
            (201, 422) => assert_eq!(sold.1["code"], "validation_error"),
            (409, 201) => assert_eq!(opened.1["code"], "opening_exists"),
            other => panic!("{}: {other:?} {opened:?} {sold:?}", app.engine),
        }
        let active: Vec<Value> = operations(&app, &token)
            .await
            .into_iter()
            .filter(|op| op["status"] == "active" && op["kind"] != "cancellation")
            .collect();
        assert_eq!(active.len(), 1, "{}: {active:?}", app.engine);
    }
}

#[tokio::test]
async fn an_opening_waits_for_a_posting_in_flight() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let mut posting = app.store().begin().await.unwrap();
        posting.settings_for_posting().await.unwrap();

        let body = cash_only(&books, "2023-03-31", 100);
        let mut opening = Box::pin(post(&app, "/opening", &token, &body));
        let early = tokio::time::timeout(Duration::from_millis(500), &mut opening).await;
        assert!(
            early.is_err(),
            "{}: the opening did not wait: {early:?}",
            app.engine
        );
        posting.commit().await.unwrap();

        let (status, response) = opening.await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(balance(&app, &token, &books.cash).await, (100, 100));
    }
}

#[tokio::test]
async fn opening_validation() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        let repair = service(&app, &token).await;
        let retired = product(&app, &token, "Retired", false).await;
        patch(
            &app,
            &format!("/products/{retired}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        let closed_account = account(&app, &token, "Old", "MXN").await;
        patch(
            &app,
            &format!("/money-accounts/{closed_account}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        let gone = contact(&app, &token, "Gone").await;
        patch(
            &app,
            &format!("/contacts/{gone}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        let unknown = "01890000-0000-7000-8000-000000000000";
        let date = "2023-03-31";
        let money = |line: Value| json!({ "date": date, "money": [line] });
        let stock_of = |line: Value| json!({ "date": date, "inventory": [line] });
        let owed = |line: Value| json!({ "date": date, "receivables": [line] });
        let owing = |line: Value| json!({ "date": date, "payables": [line] });
        let asset = |line: Value| json!({ "date": date, "assets": [line] });
        let van = |field: &str, value: Value| {
            let mut line = json!({ "name": "Van", "category": "vehicle", "cost_base": 1_000, "in_service_date": "2023-01-01", "accumulated_base": 0 });
            line[field] = value;
            asset(line)
        };
        let item = |field: &str, value: Value| {
            let mut line = json!({ "contact_id": books.customer, "currency": "MXN", "amount": 1_000, "vat_pending_base": 0 });
            line[field] = value;
            line
        };
        let cases = vec![
            json!({ "date": date }),
            json!({ "date": date, "money": [], "inventory": [], "receivables": [], "payables": [], "assets": [] }),
            json!({ "date": date, "extra": 1 }),
            json!({ "money": [{ "money_account_id": books.cash, "amount": 1 }] }),
            money(json!({ "money_account_id": books.cash, "amount": 0 })),
            money(json!({ "money_account_id": books.cash, "amount": -5 })),
            money(json!({ "money_account_id": books.cash, "amount": 5, "rate": "1" })),
            money(json!({ "money_account_id": books.dollars, "amount": 5 })),
            money(json!({ "money_account_id": books.dollars, "amount": 5, "rate": "abc" })),
            money(json!({ "money_account_id": books.dollars, "amount": 1, "rate": "0.000001" })),
            money(json!({ "money_account_id": closed_account, "amount": 5 })),
            money(json!({ "money_account_id": unknown, "amount": 5 })),
            stock_of(json!({ "product_id": books.cable, "quantity": "0", "cost_base": 5 })),
            stock_of(json!({ "product_id": books.cable, "quantity": "1", "cost_base": -1 })),
            stock_of(json!({ "product_id": books.cable, "quantity": "1", "cost_base": 0 })),
            stock_of(
                json!({ "product_id": books.cable, "quantity": "1", "cost_base": 5, "serials": [{ "serial": "X", "cost_base": 5 }] }),
            ),
            stock_of(json!({ "product_id": books.phone, "quantity": "1", "cost_base": 5 })),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "2", "cost_base": 5, "serials": [{ "serial": "X", "cost_base": 5 }] }),
            ),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "1.5", "cost_base": 5, "serials": [{ "serial": "X", "cost_base": 5 }] }),
            ),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "1", "cost_base": 6, "serials": [{ "serial": "X", "cost_base": 5 }] }),
            ),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "1", "cost_base": -5, "serials": [{ "serial": "X", "cost_base": -5 }] }),
            ),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "2", "cost_base": 10, "serials": [{ "serial": "X", "cost_base": 5 }, { "serial": " X ", "cost_base": 5 }] }),
            ),
            stock_of(
                json!({ "product_id": books.phone, "quantity": "1", "cost_base": 5, "serials": [{ "serial": " ", "cost_base": 5 }] }),
            ),
            stock_of(json!({ "product_id": repair, "quantity": "1", "cost_base": 5 })),
            stock_of(json!({ "product_id": retired, "quantity": "1", "cost_base": 5 })),
            stock_of(json!({ "product_id": unknown, "quantity": "1", "cost_base": 5 })),
            owed(item("amount", json!(0))),
            owed(item("vat_pending_base", json!(-1))),
            owed(item("vat_pending_base", json!(1_001))),
            owed(item("currency", json!("XYZ"))),
            owed(item("rate", json!("1"))),
            owed(item("contact_id", json!(gone))),
            owed(item("contact_id", json!(unknown))),
            owing(
                json!({ "contact_id": books.supplier, "currency": "USD", "amount": 100, "vat_pending_base": 0 }),
            ),
            owing(
                json!({ "contact_id": books.supplier, "currency": "USD", "amount": 100, "rate": "10", "vat_pending_base": 1_001 }),
            ),
            van("cost_base", json!(0)),
            van("accumulated_base", json!(-1)),
            van("accumulated_base", json!(1_001)),
            van("in_service_date", json!("2023-04-01")),
            van("annual_rate_bp", json!(0)),
            van("annual_rate_bp", json!(10_001)),
            van("category", json!("boat")),
            van("name", json!("  ")),
            json!({ "date": date, "money": [{ "money_account_id": books.cash, "amount": 5 }], "inventory": [{ "product_id": books.cable, "quantity": "1", "cost_base": 5 }, { "product_id": unknown, "quantity": "1", "cost_base": 5 }] }),
        ];
        for body in &cases {
            refused(&app, &token, body, 422, "validation_error").await;
        }

        let bought = created(
            &app,
            "/purchases",
            &token,
            "operation",
            &json!({
                "date": "2023-01-10",
                "currency": "MXN",
                "payment": { "type": "credit" },
                "lines": [{ "product_id": books.phone, "quantity": "1", "unit_price": 100, "tax": "exempt", "serials": ["TAKEN"] }],
            }),
        )
        .await;
        let (status, response) = cancel(&app, &token, &bought).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let taken = stock_of(
            json!({ "product_id": books.phone, "quantity": "1", "cost_base": 5, "serials": [{ "serial": "TAKEN", "cost_base": 5 }] }),
        );

        let mut tx = app.store().begin().await.unwrap();
        tx.lock_settings().await.unwrap();
        tx.set_closed_through(chrono::NaiveDate::from_ymd_opt(2023, 3, 31).unwrap())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        refused(
            &app,
            &token,
            &cash_only(&books, date, 5),
            409,
            "period_closed",
        )
        .await;
        let mut taken = taken;
        taken["date"] = json!("2023-04-01");
        open(&app, &token, &taken).await;
        let mut units = serial_statuses(&app, &token, &books.phone).await;
        units.sort();
        assert_eq!(
            units,
            vec![
                ("TAKEN".into(), "cancelled".into()),
                ("TAKEN".into(), "in_stock".into())
            ],
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn only_owners_can_open() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let books = books(&app, &owner).await;
        let body = cash_only(&books, "2023-03-31", 100);
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        for token in [&bookkeeper, &viewer] {
            refused(&app, token, &body, 403, "forbidden").await;
            assert_error(
                &app,
                post(&app, "/opening", token, &json!({})).await,
                403,
                "forbidden",
            );
        }
        assert_error(
            &app,
            post(&app, "/opening", "nope", &body).await,
            401,
            "unauthenticated",
        );
        assert_eq!(operations(&app, &owner).await.len(), 0, "{}", app.engine);
    }
}

#[tokio::test]
async fn close_before_the_opening_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let books = books(&app, &token).await;
        open(&app, &token, &full(&books, "2023-03-15", ["SN-1", "SN-2"])).await;
        for through in ["2023-02-28", "2022-12-31"] {
            assert_error(
                &app,
                close(&app, &token, through).await,
                422,
                "validation_error",
            );
        }
        let (status, response) = close(&app, &token, "2023-03-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(response["depreciation_operations"], json!([]));
        let (status, response) = close(&app, &token, "2023-04-30").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(
            response["depreciation_operations"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_opening() {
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
        let opening = &document["paths"]["/api/v1/opening"]["post"];
        assert_eq!(opening["tags"], json!(["opening"]), "{}", app.engine);
        assert_eq!(opening["security"], json!([{ "bearer": [] }]));
        for status in ["201", "401", "403", "409", "422", "500"] {
            assert!(opening["responses"][status].is_object(), "{status}");
        }
        assert_eq!(
            document["components"]["schemas"]["OpeningRequest"]["required"],
            json!(["date"])
        );
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|t| t["name"] == "opening"));
    }
}
