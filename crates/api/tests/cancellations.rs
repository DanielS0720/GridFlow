mod common;

use std::time::Duration;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, category_id, created, engines, get, net, operation_id, post,
    product, stock, vat16,
};
use gridflow_core::{AccountRef, Quantity, SystemAccount};
use serde_json::{Value, json};

type LayerView = (i32, String, i64, String, i64, bool);

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn credit() -> Value {
    json!({ "type": "credit" })
}

fn line(product_id: &str, quantity: &str, unit_price: i64, tax: Value) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit_price": unit_price, "tax": tax })
}

fn serial_line(product_id: &str, unit_price: i64, serials: &[&str]) -> Value {
    json!({
        "product_id": product_id,
        "quantity": serials.len().to_string(),
        "unit_price": unit_price,
        "tax": "exempt",
        "serials": serials,
    })
}

async fn purchase(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({ "date": date, "currency": "MXN", "payment": credit(), "lines": lines });
    created(app, "/purchases", token, "operation", &body).await
}

async fn sale(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({ "date": date, "currency": "MXN", "payment": credit(), "lines": lines });
    created(app, "/sales", token, "operation", &body).await
}

async fn adjust(app: &TestApp, token: &str, lines: Value) -> Value {
    let body = json!({ "date": "2027-02-01", "lines": lines });
    created(app, "/inventory-adjustments", token, "operation", &body).await
}

async fn reduce(
    app: &TestApp,
    token: &str,
    path: &str,
    field: &str,
    of: &Value,
    lines: Value,
) -> Value {
    let body = json!({ "date": "2027-01-20", field: of["id"], "lines": lines });
    created(app, path, token, "operation", &body).await
}

fn path(operation: &Value) -> String {
    format!("/operations/{}/cancel", operation["id"].as_str().unwrap())
}

async fn cancel(app: &TestApp, token: &str, operation: &Value, date: &str) -> (u16, Value) {
    post(app, &path(operation), token, &json!({ "date": date })).await
}

async fn cancelled(app: &TestApp, token: &str, operation: &Value) -> Value {
    let (status, mut body) = cancel(app, token, operation, "2027-03-01").await;
    assert_eq!(status, 201, "{}: {body}", app.engine);
    assert_eq!(body["warnings"], json!([]));
    let cancellation = body["operation"].take();
    assert_eq!(cancellation["kind"], "cancellation");
    assert_eq!(cancellation["cancels_id"], operation["id"]);
    assert_eq!(cancellation["related_id"], Value::Null);
    assert_eq!(cancellation["status"], "active");
    assert_eq!(cancellation["lines"], json!([]));
    assert_eq!(cancellation["settlements"], json!([]));
    assert_reverses(operation, &cancellation);
    assert_eq!(status_of(app, token, operation).await, "cancelled");
    cancellation
}

fn assert_reverses(original: &Value, cancellation: &Value) {
    let entry = &cancellation["entry"];
    assert_eq!(entry["reverses"], original["entry"]["id"]);
    assert_eq!(entry["date"], cancellation["date"]);
    let before = original["entry"]["lines"].as_array().unwrap();
    let after = entry["lines"].as_array().unwrap();
    assert_eq!(before.len(), after.len());
    for (x, y) in before.iter().zip(after) {
        assert_eq!(x["account"], y["account"]);
        assert_eq!(x["money_account_id"], y["money_account_id"]);
        assert_eq!(x["category_id"], y["category_id"]);
        assert_eq!(x["debit"], y["credit"]);
        assert_eq!(x["credit"], y["debit"]);
    }
}

async fn status_of(app: &TestApp, token: &str, operation: &Value) -> String {
    let id = operation["id"].as_str().unwrap();
    let (status, body) = get(app, &format!("/operations/{id}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operation"]["status"].as_str().unwrap().to_owned()
}

async fn layers(app: &TestApp, operation: &Value) -> Vec<LayerView> {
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

fn layer(qty_in: &str, cost_in: i64, left: &str, cost_left: i64, active: bool) -> LayerView {
    (
        0,
        qty_in.to_owned(),
        cost_in,
        left.to_owned(),
        cost_left,
        active,
    )
}

async fn open_item(app: &TestApp, token: &str, kind: &str, operation: &Value) -> Value {
    let (status, body) = get(app, &format!("/open-items?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap()
        .clone()
}

async fn owed(app: &TestApp, token: &str, kind: &str, operation: &Value) -> (i64, i64, i64, bool) {
    let item = open_item(app, token, kind, operation).await;
    (
        item["outstanding"].as_i64().unwrap(),
        item["outstanding_base"].as_i64().unwrap(),
        item["vat_pending_base"].as_i64().unwrap(),
        item["active"].as_bool().unwrap(),
    )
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

fn movements(operation: &Value) -> Vec<(String, i64, i64)> {
    let mut found: Vec<(String, i64, i64)> = operation["movements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["money_account_id"].as_str().unwrap().to_owned(),
                m["amount"].as_i64().unwrap(),
                m["amount_base"].as_i64().unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

async fn serials(app: &TestApp, token: &str, product_id: &str) -> Vec<(String, i64, String)> {
    let (status, body) = get(app, &format!("/products/{product_id}/serials"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let mut found: Vec<(String, i64, String)> = body["serials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["serial"].as_str().unwrap().to_owned(),
                s["cost"].as_i64().unwrap(),
                s["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    found.sort();
    found
}

fn unit(serial: &str, cost: i64, status: &str) -> (String, i64, String) {
    (serial.to_owned(), cost, status.to_owned())
}

async fn snapshot(app: &TestApp, token: &str, serial_products: &[&str]) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    let (_, products) = get(app, "/products", token).await;
    let (_, receivables) = get(app, "/open-items?kind=receivable", token).await;
    let (_, payables) = get(app, "/open-items?kind=payable", token).await;
    let mut units = Vec::new();
    for id in serial_products {
        units.push(json!(serials(app, token, id).await));
    }
    json!({
        "operations": operations,
        "accounts": accounts,
        "products": products,
        "receivables": receivables,
        "payables": payables,
        "units": units,
    })
}

async fn refused(
    app: &TestApp,
    token: &str,
    operation: &Value,
    date: &str,
    code: &str,
    serial_products: &[&str],
) {
    let before = snapshot(app, token, serial_products).await;
    assert_error(app, cancel(app, token, operation, date).await, 409, code);
    assert_eq!(
        snapshot(app, token, serial_products).await,
        before,
        "{}",
        app.engine
    );
}

async fn close_through(app: &TestApp, date: &str) {
    let mut tx = app.store().begin().await.unwrap();
    tx.lock_settings().await.unwrap();
    tx.set_closed_through(day(date)).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn cancel_credit_purchase_restores_nothing_left() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "2", 50_000, vat16())]),
        )
        .await;

        let cancellation = cancelled(&app, &token, &bought).await;
        assert_eq!(cancellation["date"], "2027-01-10", "{}", app.engine);
        assert_eq!(cancellation["currency"], "MXN");
        assert_eq!(cancellation["movements"], json!([]));
        assert_eq!(net(&cancellation, "inventory"), -100_000);
        assert_eq!(net(&cancellation, "vat_input_pending"), -16_000);
        assert_eq!(net(&cancellation, "accounts_payable"), 116_000);
        for account in ["inventory", "vat_input_pending", "accounts_payable"] {
            assert_eq!(net(&bought, account) + net(&cancellation, account), 0);
        }
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("2", 100_000, "2", 100_000, false)]
        );
        assert_eq!(
            owed(&app, &token, "payable", &bought).await,
            (0, 0, 0, false)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn cancel_purchase_after_partial_sale_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "3", 40_000, json!("exempt"))]),
        )
        .await;
        sale(
            &app,
            &token,
            "2027-01-12",
            json!([line(&cable, "1", 100_000, vat16())]),
        )
        .await;

        refused(&app, &token, &bought, "2027-03-01", "layer_consumed", &[]).await;
        assert_eq!(status_of(&app, &token, &bought).await, "active");
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("3", 120_000, "2", 80_000, true)]
        );
    }
}

#[tokio::test]
async fn cancel_sale_then_purchase_works() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "3", 40_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-12",
            json!([line(&cable, "1", 100_000, vat16())]),
        )
        .await;

        let cancellation = cancelled(&app, &token, &sold).await;
        assert_eq!(cancellation["date"], "2027-01-12", "{}", app.engine);
        assert_eq!(net(&cancellation, "revenue"), 100_000);
        assert_eq!(net(&cancellation, "vat_output_pending"), 16_000);
        assert_eq!(net(&cancellation, "accounts_receivable"), -116_000);
        assert_eq!(net(&cancellation, "cost_of_sales"), -40_000);
        assert_eq!(net(&cancellation, "inventory"), 40_000);
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("3", 120_000, "3", 120_000, true)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 120_000));
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (0, 0, 0, false)
        );

        cancelled(&app, &token, &bought).await;
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("3", 120_000, "3", 120_000, false)]
        );
    }
}

async fn usd_sale_with_collection(app: &TestApp, token: &str) -> (Value, Value, String) {
    let cable = product(app, token, "Cable", false).await;
    purchase(
        app,
        token,
        "2027-01-05",
        json!([line(&cable, "1", 1_000_000, json!("exempt"))]),
    )
    .await;
    let body = json!({
        "date": "2027-01-10",
        "currency": "USD",
        "rate": "17",
        "payment": credit(),
        "lines": [line(&cable, "1", 100_000, vat16())],
    });
    let sold = created(app, "/sales", token, "operation", &body).await;
    let dollars = account(app, token, "Banco USD", "USD").await;
    let item = open_item(app, token, "receivable", &sold).await;
    let body = json!({
        "date": "2027-01-20",
        "money_account_id": dollars,
        "amount": 58_000,
        "rate": "18",
        "allocations": [{ "open_item_id": item["id"], "amount": 58_000 }],
    });
    let collection = created(app, "/collections", token, "operation", &body).await;
    assert_eq!(
        owed(app, token, "receivable", &sold).await,
        (58_000, 986_000, 136_000, true)
    );
    assert_eq!(balance(app, token, &dollars).await, (58_000, 1_044_000));
    (sold, collection, dollars)
}

#[tokio::test]
async fn cancel_collection_reopens_invoice() {
    for app in engines().await {
        let token = app.owner_token().await;
        let (sold, collection, dollars) = usd_sale_with_collection(&app, &token).await;

        let cancellation = cancelled(&app, &token, &collection).await;
        assert_eq!(cancellation["date"], "2027-01-20", "{}", app.engine);
        assert_eq!(cancellation["currency"], "USD");
        assert_eq!(cancellation["rate"], "18.000000");
        assert_eq!(net(&cancellation, "money"), -1_044_000);
        assert_eq!(net(&cancellation, "accounts_receivable"), 986_000);
        assert_eq!(net(&cancellation, "fx_gain"), 58_000);
        assert_eq!(net(&cancellation, "vat_output_pending"), -136_000);
        assert_eq!(net(&cancellation, "vat_output_collected"), 136_000);
        assert_eq!(
            movements(&cancellation),
            vec![(dollars.clone(), -58_000, -1_044_000)]
        );
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (116_000, 1_972_000, 272_000, true)
        );
        assert_eq!(balance(&app, &token, &dollars).await, (0, 0));

        cancelled(&app, &token, &sold).await;
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (0, 0, 0, false)
        );
    }
}

#[tokio::test]
async fn cancel_invoice_with_collection_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let (sold, collection, _) = usd_sale_with_collection(&app, &token).await;
        refused(&app, &token, &sold, "2027-03-01", "has_dependents", &[]).await;
        assert_eq!(status_of(&app, &token, &sold).await, "active");
        assert_eq!(status_of(&app, &token, &collection).await, "active");
    }
}

#[tokio::test]
async fn cancel_in_closed_period_posts_on_request_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "2", 40_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "1", 100_000, vat16())]),
        )
        .await;
        close_through(&app, "2027-01-31").await;

        refused(&app, &token, &sold, "2027-01-31", "period_closed", &[]).await;
        refused(&app, &token, &sold, "2027-01-10", "period_closed", &[]).await;

        let (status, body) = cancel(&app, &token, &sold, "2027-02-03").await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        let cancellation = &body["operation"];
        assert_eq!(cancellation["date"], "2027-02-03");
        assert_eq!(cancellation["entry"]["date"], "2027-02-03");
        assert_reverses(&sold, cancellation);
        assert_eq!(status_of(&app, &token, &sold).await, "cancelled");
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 80_000));
    }
}

#[tokio::test]
async fn cancel_twice_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "1", 40_000, json!("exempt"))]),
        )
        .await;
        let cancellation = cancelled(&app, &token, &bought).await;

        refused(
            &app,
            &token,
            &bought,
            "2027-03-01",
            "already_cancelled",
            &[],
        )
        .await;
        refused(
            &app,
            &token,
            &cancellation,
            "2027-03-01",
            "not_cancellable",
            &[],
        )
        .await;
        assert_eq!(status_of(&app, &token, &cancellation).await, "active");
    }
}

#[tokio::test]
async fn viewer_cannot_cancel() {
    for app in engines().await {
        let token = app.owner_token().await;
        let viewer = app.viewer_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "1", 40_000, json!("exempt"))]),
        )
        .await;

        let before = snapshot(&app, &token, &[]).await;
        assert_error(
            &app,
            cancel(&app, &viewer, &bought, "2027-03-01").await,
            403,
            "forbidden",
        );
        let unknown = json!({ "id": "0193a0a0-0000-7000-8000-000000000000" });
        assert_error(
            &app,
            cancel(&app, &token, &unknown, "2027-03-01").await,
            404,
            "not_found",
        );
        let long = json!({ "date": "2027-03-01", "memo": "x".repeat(501) });
        assert_error(
            &app,
            post(&app, &path(&bought), &token, &long).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token, &[]).await, before, "{}", app.engine);

        let body = json!({ "date": "2027-03-01", "memo": "Wrong supplier" });
        let (status, response) = post(&app, &path(&bought), &bookkeeper, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["operation"]["memo"], "Wrong supplier");
        assert_eq!(status_of(&app, &viewer, &bought).await, "cancelled");
    }
}

#[tokio::test]
async fn cancel_cash_expense() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": pesos },
            "lines": [{ "category_id": rent, "description": "Renta", "subtotal": 10_000, "tax": vat16() }],
        });
        let expense = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(balance(&app, &token, &pesos).await, (-11_600, -11_600));

        let cancellation = cancelled(&app, &token, &expense).await;
        assert_eq!(net(&cancellation, "operating_expenses"), -10_000);
        assert_eq!(net(&cancellation, "money"), 11_600);
        assert_eq!(
            movements(&cancellation),
            vec![(pesos.clone(), 11_600, 11_600)]
        );
        assert_eq!(balance(&app, &token, &pesos).await, (0, 0));
        assert_eq!(
            owed(&app, &token, "payable", &expense).await,
            (0, 0, 0, false)
        );
    }
}

#[tokio::test]
async fn cancel_usd_to_mxn_transfer() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = json!({
            "date": "2027-03-01",
            "from_account_id": dollars,
            "to_account_id": pesos,
            "amount_sent": 100_000,
            "amount_received": 1_750_000,
        });
        let transfer = created(&app, "/transfers", &token, "operation", &body).await;

        let cancellation = cancelled(&app, &token, &transfer).await;
        assert_eq!(cancellation["date"], "2027-03-01", "{}", app.engine);
        let mut expected = vec![
            (dollars.clone(), 100_000, 1_750_000),
            (pesos.clone(), -1_750_000, -1_750_000),
        ];
        expected.sort();
        assert_eq!(movements(&cancellation), expected);
        assert_eq!(balance(&app, &token, &dollars).await, (0, 0));
        assert_eq!(balance(&app, &token, &pesos).await, (0, 0));
    }
}

#[tokio::test]
async fn cancel_owner_contribution() {
    for app in engines().await {
        let token = app.owner_token().await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = json!({ "date": "2027-03-02", "money_account_id": pesos, "amount": 50_000 });
        let contribution = created(&app, "/owner-contributions", &token, "operation", &body).await;

        let cancellation = cancelled(&app, &token, &contribution).await;
        assert_eq!(net(&cancellation, "owner_equity"), 50_000, "{}", app.engine);
        assert_eq!(net(&cancellation, "money"), -50_000);
        assert_eq!(
            movements(&cancellation),
            vec![(pesos.clone(), -50_000, -50_000)]
        );
        assert_eq!(balance(&app, &token, &pesos).await, (0, 0));
    }
}

#[tokio::test]
async fn cancel_adjustments_in_and_out() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "4", 2_500, json!("exempt"))]),
        )
        .await;
        let out = adjust(
            &app,
            &token,
            json!([{ "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "1" }]),
        )
        .await;
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 7_500));
        let cancellation = cancelled(&app, &token, &out).await;
        assert_eq!(net(&cancellation, "shrinkage"), -2_500, "{}", app.engine);
        assert_eq!(net(&cancellation, "inventory"), 2_500);
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 10_000));
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("4", 10_000, "4", 10_000, true)]
        );

        let wire = product(&app, &token, "Wire", false).await;
        let surplus = json!([{ "product_id": wire, "kind": "count", "direction": "in", "quantity": "3", "value_base": 4_500 }]);
        let found = adjust(&app, &token, surplus.clone()).await;
        let cancellation = cancelled(&app, &token, &found).await;
        assert_eq!(net(&cancellation, "inventory"), -4_500);
        assert_eq!(net(&cancellation, "other_income"), 4_500);
        assert_eq!(
            layers(&app, &found).await,
            vec![layer("3", 4_500, "3", 4_500, false)]
        );
        assert_eq!(stock(&app, &token, &wire).await, ("0".to_owned(), 0));

        let found = adjust(&app, &token, surplus).await;
        sale(
            &app,
            &token,
            "2027-02-05",
            json!([line(&wire, "1", 3_000, json!("exempt"))]),
        )
        .await;
        refused(&app, &token, &found, "2027-03-01", "layer_consumed", &[]).await;
    }
}

#[tokio::test]
async fn cancel_serial_adjustments() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let out = adjust(
            &app,
            &token,
            json!([{ "product_id": phone, "kind": "shrinkage", "direction": "out", "quantity": "1", "serials": ["SN1"] }]),
        )
        .await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "written_off"),
                unit("SN2", 30_000, "in_stock")
            ]
        );
        cancelled(&app, &token, &out).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN2", 30_000, "in_stock")
            ],
            "{}",
            app.engine
        );

        let found = adjust(
            &app,
            &token,
            json!([{ "product_id": phone, "kind": "count", "direction": "in", "quantity": "1", "value_base": 20_000, "serials": ["SN3"] }]),
        )
        .await;
        cancelled(&app, &token, &found).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN2", 30_000, "in_stock"),
                unit("SN3", 20_000, "cancelled")
            ]
        );
        assert_eq!(stock(&app, &token, &phone).await, ("2".to_owned(), 60_000));
    }
}

#[tokio::test]
async fn cancel_customer_return() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "3", 40_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "2", 100_000, vat16())]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "quantity": "1" }]);
        let back = reduce(
            &app,
            &token,
            "/customer-returns",
            "sale_id",
            &sold,
            lines.clone(),
        )
        .await;
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (116_000, 116_000, 16_000, true)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 80_000));
        refused(&app, &token, &sold, "2027-03-01", "has_dependents", &[]).await;

        let cancellation = cancelled(&app, &token, &back).await;
        assert_eq!(net(&cancellation, "revenue"), -100_000, "{}", app.engine);
        assert_eq!(net(&cancellation, "inventory"), -40_000);
        assert_eq!(net(&cancellation, "cost_of_sales"), 40_000);
        assert_eq!(net(&cancellation, "accounts_receivable"), 116_000);
        assert_eq!(
            layers(&app, &back).await,
            vec![layer("1", 40_000, "1", 40_000, false)]
        );
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (232_000, 232_000, 32_000, true)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 40_000));

        let again = reduce(&app, &token, "/customer-returns", "sale_id", &sold, lines).await;
        sale(
            &app,
            &token,
            "2027-01-25",
            json!([line(&cable, "2", 100_000, vat16())]),
        )
        .await;
        refused(&app, &token, &again, "2027-03-01", "layer_consumed", &[]).await;
    }
}

#[tokio::test]
async fn a_cancelled_purchase_frees_its_serials() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let first = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        cancelled(&app, &token, &first).await;
        purchase(
            &app,
            &token,
            "2027-01-06",
            json!([serial_line(&phone, 40_000, &["SN1"])]),
        )
        .await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "cancelled"),
                unit("SN1", 40_000, "in_stock"),
                unit("SN2", 30_000, "cancelled"),
            ],
            "{}",
            app.engine
        );
        assert_error(
            &app,
            post(
                &app,
                "/purchases",
                &token,
                &json!({ "date": "2027-01-07", "currency": "MXN", "payment": credit(), "lines": [serial_line(&phone, 1, &["SN1"])] }),
            )
            .await,
            409,
            "serial_taken",
        );

        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            json!([serial_line(&phone, 50_000, &["SN1"])]),
        )
        .await;
        assert_eq!(net(&sold, "cost_of_sales"), 40_000, "{}", app.engine);
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "cancelled"),
                unit("SN1", 40_000, "sold"),
                unit("SN2", 30_000, "cancelled"),
            ]
        );
        assert_error(
            &app,
            post(
                &app,
                "/sales",
                &token,
                &json!({ "date": "2027-01-11", "currency": "MXN", "payment": credit(), "lines": [serial_line(&phone, 50_000, &["SN2"])] }),
            )
            .await,
            409,
            "serial_unavailable",
        );
        assert_eq!(stock(&app, &token, &phone).await, ("0".into(), 0));
    }
}

#[tokio::test]
async fn cancel_serial_customer_return() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            json!([serial_line(&phone, 50_000, &["SN1"])]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]);
        let back = reduce(
            &app,
            &token,
            "/customer-returns",
            "sale_id",
            &sold,
            lines.clone(),
        )
        .await;
        cancelled(&app, &token, &back).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![unit("SN1", 30_000, "sold"), unit("SN2", 30_000, "in_stock")],
            "{}",
            app.engine
        );

        let again = reduce(&app, &token, "/customer-returns", "sale_id", &sold, lines).await;
        sale(
            &app,
            &token,
            "2027-01-25",
            json!([serial_line(&phone, 50_000, &["SN1"])]),
        )
        .await;
        refused(
            &app,
            &token,
            &again,
            "2027-03-01",
            "layer_consumed",
            &[&phone],
        )
        .await;
    }
}

#[tokio::test]
async fn cancel_supplier_return() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "3", 40_000, vat16())]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "quantity": "1" }]);
        let back = reduce(
            &app,
            &token,
            "/supplier-returns",
            "purchase_id",
            &bought,
            lines,
        )
        .await;
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("3", 120_000, "2", 80_000, true)]
        );
        assert_eq!(
            owed(&app, &token, "payable", &bought).await,
            (92_800, 92_800, 12_800, true)
        );

        let cancellation = cancelled(&app, &token, &back).await;
        assert_eq!(net(&cancellation, "inventory"), 40_000, "{}", app.engine);
        assert_eq!(net(&cancellation, "accounts_payable"), -46_400);
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("3", 120_000, "3", 120_000, true)]
        );
        assert_eq!(
            owed(&app, &token, "payable", &bought).await,
            (139_200, 139_200, 19_200, true)
        );
        cancelled(&app, &token, &bought).await;
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));

        let phone = product(&app, &token, "Phone", true).await;
        let phones = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]);
        let back = reduce(
            &app,
            &token,
            "/supplier-returns",
            "purchase_id",
            &phones,
            lines,
        )
        .await;
        assert_eq!(
            serials(&app, &token, &phone).await[0],
            unit("SN1", 30_000, "returned")
        );
        cancelled(&app, &token, &back).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN2", 30_000, "in_stock")
            ]
        );
    }
}

#[tokio::test]
async fn cancel_supplier_return_when_serial_reused() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let back = reduce(
            &app,
            &token,
            "/supplier-returns",
            "purchase_id",
            &bought,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        )
        .await;
        let again = purchase(
            &app,
            &token,
            "2027-01-25",
            json!([serial_line(&phone, 40_000, &["SN1"])]),
        )
        .await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "returned"),
                unit("SN1", 40_000, "in_stock"),
                unit("SN2", 30_000, "in_stock")
            ]
        );

        refused(&app, &token, &back, "2027-03-01", "serial_taken", &[&phone]).await;
        assert_eq!(status_of(&app, &token, &back).await, "active");

        cancelled(&app, &token, &again).await;
        cancelled(&app, &token, &back).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN1", 40_000, "cancelled"),
                unit("SN2", 30_000, "in_stock")
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            stock(&app, &token, &phone).await,
            ("2".to_owned(), 60_000),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn cancel_write_off_when_serial_reused() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let out = adjust(
            &app,
            &token,
            json!([{ "product_id": phone, "kind": "shrinkage", "direction": "out", "quantity": "1", "serials": ["SN1"] }]),
        )
        .await;
        let again = purchase(
            &app,
            &token,
            "2027-02-05",
            json!([serial_line(&phone, 40_000, &["SN1"])]),
        )
        .await;

        refused(&app, &token, &out, "2027-03-01", "serial_taken", &[&phone]).await;

        cancelled(&app, &token, &again).await;
        cancelled(&app, &token, &out).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN1", 40_000, "cancelled"),
                unit("SN2", 30_000, "in_stock")
            ],
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn an_older_unit_brought_back_is_the_live_one() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let first = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1"])]),
        )
        .await;
        let first_back = reduce(
            &app,
            &token,
            "/supplier-returns",
            "purchase_id",
            &first,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        )
        .await;
        let second = purchase(
            &app,
            &token,
            "2027-01-25",
            json!([serial_line(&phone, 40_000, &["SN1"])]),
        )
        .await;
        let second_back = created(
            &app,
            "/supplier-returns",
            &token,
            "operation",
            &json!({
                "date": "2027-02-01",
                "purchase_id": second["id"],
                "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }],
            }),
        )
        .await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "returned"),
                unit("SN1", 40_000, "returned")
            ]
        );

        cancelled(&app, &token, &first_back).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN1", 40_000, "returned")
            ],
            "{}",
            app.engine
        );
        let sold = sale(
            &app,
            &token,
            "2027-02-10",
            json!([serial_line(&phone, 50_000, &["SN1"])]),
        )
        .await;
        assert_eq!(net(&sold, "cost_of_sales"), 30_000, "{}", app.engine);
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![unit("SN1", 30_000, "sold"), unit("SN1", 40_000, "returned")]
        );
        refused(
            &app,
            &token,
            &second_back,
            "2027-03-01",
            "serial_taken",
            &[&phone],
        )
        .await;
    }
}

#[tokio::test]
async fn cancel_sale_discount() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "3", 40_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "2", 100_000, vat16())]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "subtotal": 20_000 }]);
        let discount = reduce(
            &app,
            &token,
            "/sale-discounts",
            "operation_id",
            &sold,
            lines,
        )
        .await;
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (208_800, 208_800, 28_800, true)
        );

        let cancellation = cancelled(&app, &token, &discount).await;
        assert_eq!(net(&cancellation, "revenue"), -20_000, "{}", app.engine);
        assert_eq!(net(&cancellation, "accounts_receivable"), 23_200);
        assert_eq!(
            owed(&app, &token, "receivable", &sold).await,
            (232_000, 232_000, 32_000, true)
        );
        cancelled(&app, &token, &sold).await;
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 120_000));
    }
}

#[tokio::test]
async fn cancel_purchase_discount_that_repriced_a_layer() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "2", 50_000, json!("exempt"))]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "subtotal": 10_000 }]);
        let discount = reduce(
            &app,
            &token,
            "/purchase-discounts",
            "operation_id",
            &bought,
            lines.clone(),
        )
        .await;
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("2", 90_000, "2", 90_000, true)]
        );

        let cancellation = cancelled(&app, &token, &discount).await;
        assert_eq!(net(&cancellation, "inventory"), 10_000, "{}", app.engine);
        assert_eq!(net(&cancellation, "accounts_payable"), -10_000);
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("2", 100_000, "2", 100_000, true)]
        );
        assert_eq!(
            owed(&app, &token, "payable", &bought).await,
            (100_000, 100_000, 0, true)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 100_000));

        let again = reduce(
            &app,
            &token,
            "/purchase-discounts",
            "operation_id",
            &bought,
            lines,
        )
        .await;
        sale(
            &app,
            &token,
            "2027-01-25",
            json!([line(&cable, "1", 80_000, json!("exempt"))]),
        )
        .await;
        refused(&app, &token, &again, "2027-03-01", "layer_consumed", &[]).await;
    }
}

#[tokio::test]
async fn cancel_purchase_discount_that_repriced_serial_units() {
    for app in engines().await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-05",
            json!([serial_line(&phone, 30_000, &["SN1", "SN2"])]),
        )
        .await;
        let lines = json!([{ "source_line_no": 0, "subtotal": 10_001 }]);
        let discount = reduce(
            &app,
            &token,
            "/purchase-discounts",
            "operation_id",
            &bought,
            lines.clone(),
        )
        .await;
        let repriced = serials(&app, &token, &phone).await;
        assert_eq!(repriced[0].1 + repriced[1].1, 49_999, "{}", app.engine);

        cancelled(&app, &token, &discount).await;
        assert_eq!(
            serials(&app, &token, &phone).await,
            vec![
                unit("SN1", 30_000, "in_stock"),
                unit("SN2", 30_000, "in_stock")
            ]
        );
        assert_eq!(stock(&app, &token, &phone).await, ("2".to_owned(), 60_000));

        let again = reduce(
            &app,
            &token,
            "/purchase-discounts",
            "operation_id",
            &bought,
            lines,
        )
        .await;
        sale(
            &app,
            &token,
            "2027-01-25",
            json!([serial_line(&phone, 50_000, &["SN1"])]),
        )
        .await;
        refused(
            &app,
            &token,
            &again,
            "2027-03-01",
            "layer_consumed",
            &[&phone],
        )
        .await;
    }
}

#[tokio::test]
async fn the_openapi_document_describes_cancellations() {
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
        let post = &document["paths"]["/api/v1/operations/{id}/cancel"]["post"];
        assert!(post.is_object(), "{}", app.engine);
        assert_eq!(post["tags"], json!(["operations"]));
        assert_eq!(post["security"], json!([{ "bearer": [] }]));
        for status in ["201", "401", "403", "404", "409", "422", "500"] {
            assert!(post["responses"][status].is_object(), "{status}");
        }
        let conflicts = post["responses"]["409"]["description"].as_str().unwrap();
        for code in [
            "already_cancelled",
            "not_cancellable",
            "has_dependents",
            "layer_consumed",
            "serial_taken",
            "period_closed",
            "not_initialized",
        ] {
            assert!(conflicts.contains(code), "{code}");
        }
        let described = post["description"].as_str().unwrap();
        assert!(described.contains("production order"), "{}", app.engine);
        let list = &document["paths"]["/api/v1/operations"]["get"];
        let kind = list["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|parameter| parameter["name"] == "kind")
            .unwrap();
        assert!(
            kind["description"]
                .as_str()
                .unwrap()
                .contains("`production`")
        );
        let request = &document["components"]["schemas"]["CancelRequest"];
        assert_eq!(request["required"], json!(["date"]));
    }
}

async fn ledger(app: &TestApp, account: SystemAccount) -> i64 {
    app.store()
        .account_balance(&AccountRef::System(account), day("2027-12-31"))
        .await
        .unwrap()
}

async fn open_base(app: &TestApp, token: &str, kind: &str) -> i64 {
    let (status, body) = get(app, &format!("/open-items?kind={kind}&open=true"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["outstanding_base"].as_i64().unwrap())
        .sum()
}

async fn assert_books_agree(app: &TestApp, token: &str) {
    let (status, body) = get(app, "/products", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let stock_value: i64 = body["products"]
        .as_array()
        .unwrap()
        .iter()
        .map(|product| product["stock_value_base"].as_i64().unwrap())
        .sum();
    assert_eq!(
        ledger(app, SystemAccount::Inventory).await,
        stock_value,
        "{}",
        app.engine
    );
    assert_eq!(
        ledger(app, SystemAccount::AccountsPayable).await,
        -open_base(app, token, "payable").await,
        "{}",
        app.engine
    );
    assert_eq!(
        ledger(app, SystemAccount::AccountsReceivable).await,
        open_base(app, token, "receivable").await,
        "{}",
        app.engine
    );
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_sale_racing_the_cancel_of_its_purchase_leaves_the_books_agreeing() {
    for app in engines().await {
        let token = app.owner_token().await;
        for round in 0..4 {
            let cable = product(&app, &token, &format!("Cable {round}"), false).await;
            let bought = purchase(
                &app,
                &token,
                "2027-01-10",
                json!([line(&cable, "2", 40_000, json!("exempt"))]),
            )
            .await;
            let body = json!({
                "date": "2027-01-12",
                "currency": "MXN",
                "payment": credit(),
                "lines": [line(&cable, "2", 100_000, vat16())],
            });
            let (sold, cancelling) = tokio::join!(
                post(&app, "/sales", &token, &body),
                cancel(&app, &token, &bought, "2027-03-01")
            );
            match (sold.0, cancelling.0) {
                (201, 409) => {
                    assert_eq!(code(&cancelling.1), "layer_consumed", "{}", app.engine);
                    assert_eq!(status_of(&app, &token, &bought).await, "active");
                    assert_eq!(
                        layers(&app, &bought).await,
                        vec![layer("2", 80_000, "0", 0, true)]
                    );
                }
                (409, 201) => {
                    assert_eq!(code(&sold.1), "insufficient_stock", "{}", app.engine);
                    assert_eq!(
                        layers(&app, &bought).await,
                        vec![layer("2", 80_000, "2", 80_000, false)]
                    );
                }
                other => panic!("{}: {other:?} {sold:?} {cancelling:?}", app.engine),
            }
            assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
            assert_books_agree(&app, &token).await;
        }
    }
}

#[tokio::test]
async fn a_cancel_rereads_the_layers_a_sale_took_while_it_waited() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            json!([line(&cable, "2", 40_000, json!("exempt"))]),
        )
        .await;
        let mut selling = app.store().begin().await.unwrap();
        selling
            .lock_products(&[uuid::Uuid::parse_str(&cable).unwrap()])
            .await
            .unwrap();
        let taken = selling
            .layers_for_operation(operation_id(&bought))
            .await
            .unwrap();

        let mut cancelling = Box::pin(cancel(&app, &token, &bought, "2027-03-01"));
        let early = tokio::time::timeout(Duration::from_millis(500), &mut cancelling).await;
        assert!(early.is_err(), "{}: {early:?}", app.engine);
        selling
            .update_layer(taken[0].id, Quantity::ZERO, 0, true)
            .await
            .unwrap();
        selling.commit().await.unwrap();

        assert_error(&app, cancelling.await, 409, "layer_consumed");
        assert_eq!(status_of(&app, &token, &bought).await, "active");
        assert_eq!(
            layers(&app, &bought).await,
            vec![layer("2", 80_000, "0", 0, true)]
        );
    }
}

#[tokio::test]
async fn a_collection_racing_the_cancel_of_its_invoice_leaves_the_books_agreeing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let pesos = account(&app, &token, "Caja", "MXN").await;
        for round in 0..4 {
            let cable = product(&app, &token, &format!("Cable {round}"), false).await;
            purchase(
                &app,
                &token,
                "2027-01-05",
                json!([line(&cable, "1", 40_000, json!("exempt"))]),
            )
            .await;
            let sold = sale(
                &app,
                &token,
                "2027-01-10",
                json!([line(&cable, "1", 100_000, vat16())]),
            )
            .await;
            let item = open_item(&app, &token, "receivable", &sold).await;
            let body = json!({
                "date": "2027-01-20",
                "money_account_id": pesos,
                "amount": 116_000,
                "allocations": [{ "open_item_id": item["id"], "amount": 116_000 }],
            });
            let (collected, cancelling) = tokio::join!(
                post(&app, "/collections", &token, &body),
                cancel(&app, &token, &sold, "2027-03-01")
            );
            match (collected.0, cancelling.0) {
                (201, 409) => {
                    assert_eq!(code(&cancelling.1), "has_dependents", "{}", app.engine);
                    assert_eq!(status_of(&app, &token, &sold).await, "active");
                    assert_eq!(
                        owed(&app, &token, "receivable", &sold).await,
                        (0, 0, 0, true)
                    );
                }
                (422, 201) => {
                    assert_eq!(
                        owed(&app, &token, "receivable", &sold).await,
                        (0, 0, 0, false)
                    );
                    assert_eq!(status_of(&app, &token, &sold).await, "cancelled");
                }
                other => panic!("{}: {other:?} {collected:?} {cancelling:?}", app.engine),
            }
            assert_books_agree(&app, &token).await;
        }
    }
}

#[tokio::test]
async fn cancel_collection_below_zero_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let (_, collection, dollars) = usd_sale_with_collection(&app, &token).await;
        let body = json!({
            "date": "2027-01-25",
            "money_account_id": dollars,
            "amount": 50_000,
            "rate": "18",
        });
        created(&app, "/owner-withdrawals", &token, "operation", &body).await;
        let (status, response) = cancel(&app, &token, &collection, "2027-03-01").await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Banco USD is at -500.00 USD",
                "money_account_id": dollars,
            }]),
            "{}",
            app.engine
        );
        assert_eq!(balance(&app, &token, &dollars).await, (-50_000, -900_000));
    }
}
