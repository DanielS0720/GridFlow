mod common;

use chrono::NaiveDate;
use common::bakery::{bakery, input};
use common::{
    TestApp, account, assert_error, cancel, cancelled, created, engines_at, get, net, patch, post,
    status_of, stock,
};
use gridflow_core::{AccountRef, SystemAccount};
use serde_json::{Value, json};

const JANUARY: &str = "period=month&year=2027&month=1";
const REPORTS: [&str; 9] = [
    "income-statement",
    "expenses",
    "sales",
    "inventory",
    "vat",
    "receivables",
    "payables",
    "money-accounts",
    "fixed-assets",
];

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 2, 15).unwrap()
}

async fn report(app: &TestApp, token: &str, name: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/{name}?{JANUARY}"), token).await;
    assert_eq!(status, 200, "{} {name}: {body}", app.engine);
    body
}

async fn january_bytes(app: &TestApp, token: &str) -> Vec<(&'static str, String)> {
    let mut reports = Vec::new();
    for name in REPORTS {
        let response = app
            .client
            .get(app.url(&format!("/api/v1/reports/{name}?{JANUARY}")))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{} {name}", app.engine);
        reports.push((name, response.text().await.unwrap()));
    }
    reports
}

async fn inventory_ledger(app: &TestApp, on: &str) -> i64 {
    let inventory = AccountRef::System(SystemAccount::Inventory);
    app.store()
        .account_balance(&inventory, on.parse().unwrap())
        .await
        .unwrap()
}

async fn produce(app: &TestApp, token: &str, body: &Value) -> Value {
    created(app, "/production-orders", token, "operation", body).await
}

fn find<'a>(rows: &'a Value, field: &str, value: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row[field] == value)
        .unwrap()
}

#[tokio::test]
async fn pastry_shop_month_from_flour_to_reports() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let category = json!({ "level": "revenue", "name": "Pasteles" });
        let cakes = created(&app, "/categories", &token, "category", &category).await;
        let (status, body) = patch(
            &app,
            &format!("/products/{}", b.cake),
            &token,
            &json!({ "revenue_category_id": cakes["id"] }),
        )
        .await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        assert_eq!(inventory_ledger(&app, "2027-01-04").await, 202_600);

        let first = json!({ "date": "2027-01-05", "product_id": b.cake, "quantity": "10" });
        let first = produce(&app, &token, &first).await;
        assert_eq!(first["lines"][0]["cost_base"], 49_700, "{}", app.engine);
        let second = json!({
            "date": "2027-01-06",
            "product_id": b.cake,
            "quantity": "4",
            "inputs": [
                input(&b.flour, "1.1", "kg"),
                input(&b.sugar, "800", "g"),
                input(&b.egg, "12", "pza"),
                input(&b.butter, "0.5", "kg"),
                input(&b.milk, "500", "mL"),
            ],
        });
        let second = produce(&app, &token, &second).await;
        assert_eq!(second["lines"][0]["cost_base"], 20_060, "{}", app.engine);
        assert_eq!(
            inventory_ledger(&app, "2027-01-06").await,
            202_600,
            "{}",
            app.engine
        );

        let cash = account(&app, &token, "Caja", "MXN").await;
        let sale = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": cash },
            "lines": [{
                "product_id": b.cake, "quantity": "12", "unit_price": 15_000, "tax": "exempt",
            }],
        });
        let sale = created(&app, "/sales", &token, "operation", &sale).await;
        assert_eq!(net(&sale, "revenue"), -180_000, "{}", app.engine);
        assert_eq!(net(&sale, "cost_of_sales"), 59_730, "{}", app.engine);

        let waste = json!({
            "date": "2027-01-11",
            "lines": [
                { "product_id": b.cake, "kind": "shrinkage", "direction": "out", "quantity": "1" },
                { "product_id": b.milk, "kind": "shrinkage", "direction": "out", "quantity": "0.5" },
            ],
        });
        let waste = created(&app, "/inventory-adjustments", &token, "operation", &waste).await;
        assert_eq!(waste["lines"][0]["cost_base"], 5_015, "{}", app.engine);
        assert_eq!(waste["lines"][1]["cost_base"], 1_400, "{}", app.engine);
        assert_eq!(net(&waste, "shrinkage"), 6_415, "{}", app.engine);

        let income = report(&app, &token, "income-statement").await;
        let s = &income["statement"];
        assert_eq!(s["revenue"]["total"], 180_000, "{}", app.engine);
        let cake_sales = find(&s["revenue"]["lines"], "label", "Pasteles");
        assert_eq!(cake_sales["amount"], 180_000, "{}", app.engine);
        assert_eq!(s["cost_of_sales"]["total"], 66_145, "{}", app.engine);
        let lost = find(&s["cost_of_sales"]["lines"], "label", "Mermas");
        assert_eq!(lost["key"], "shrinkage", "{}", app.engine);
        assert_eq!(lost["amount"], 6_415, "{}", app.engine);
        assert_eq!(s["gross_profit"], 113_855, "{}", app.engine);
        let node = find(&income["sankey"]["nodes"], "id", "shrinkage");
        assert_eq!(node["value"], 6_415, "{}", app.engine);

        let inventory = report(&app, &token, "inventory").await;
        assert_eq!(inventory["as_of"], "2027-01-31", "{}", app.engine);
        assert_eq!(inventory["total_value"], 136_455, "{}", app.engine);
        assert_eq!(
            inventory_ledger(&app, "2027-01-31").await,
            136_455,
            "{}",
            app.engine
        );
        let finished = find(&inventory["by_kind"], "kind", "finished_good");
        assert_eq!(finished["value"], 5_015, "{}", app.engine);
        let cake = find(&inventory["rows"], "name", "Pastel de vainilla");
        assert_eq!(cake["on_hand"], "1", "{}", app.engine);
        assert_eq!(cake["unit"], "pza", "{}", app.engine);
        let flour = find(&inventory["rows"], "name", "Harina");
        assert_eq!(flour["on_hand"], "21.4", "{}", app.engine);
        assert_eq!(flour["unit"], "kg", "{}", app.engine);

        let answer = cancel(&app, &token, &second, "2027-01-12").await;
        assert_error(&app, answer, 409, "layer_consumed");
        assert_eq!(status_of(&app, &token, &second).await, "active");
        let too_many = json!({ "date": "2027-01-12", "product_id": b.cake, "quantity": "100" });
        let answer = post(&app, "/production-orders", &token, &too_many).await;
        assert_eq!(answer.1["details"]["line"], 0, "{}", app.engine);
        assert_error(&app, answer, 409, "insufficient_stock");

        let through = json!({ "through": "2027-01-31" });
        let (status, closed) = post(&app, "/periods/close", &token, &through).await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        let before = january_bytes(&app, &token).await;
        let february = json!({ "date": "2027-02-10", "product_id": b.cake, "quantity": "2" });
        let february = produce(&app, &token, &february).await;
        assert_eq!(february["lines"][0]["cost_base"], 9_940, "{}", app.engine);
        assert_eq!(january_bytes(&app, &token).await, before, "{}", app.engine);
        cancelled(&app, &token, &february, "2027-02-12").await;
        assert_eq!(january_bytes(&app, &token).await, before, "{}", app.engine);
        assert_eq!(
            stock(&app, &token, &b.cake).await,
            ("1".to_owned(), 5_015),
            "{}",
            app.engine
        );
    }
}
