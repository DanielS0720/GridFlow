mod common;

use chrono::NaiveDate;
use common::bakery::{add, bakery, buy, input, save_recipe};
use common::{
    TestApp, account, assert_error, cancel, cancelled, consumptions, created, engines, engines_at,
    get, net, operation_id, operations, post, status_of, stock,
};
use gridflow_api::ops::production::{ProductionInput, ProductionRequest};
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_core::{AccountRef, Quantity, SystemAccount};
use serde_json::{Value, json};
use uuid::Uuid;

const JANUARY: &str = "period=month&year=2027&month=1";

fn february() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 2, 10).unwrap()
}

async fn add_serial(app: &TestApp, token: &str, name: &str, kind: &str) -> String {
    let body = json!({ "name": name, "kind": kind, "unit": "pza", "serial_tracked": true });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

fn order(date: &str, product_id: &str, quantity: &str) -> Value {
    json!({ "date": date, "product_id": product_id, "quantity": quantity })
}

fn order_with(date: &str, product_id: &str, quantity: &str, inputs: &[Value]) -> Value {
    json!({ "date": date, "product_id": product_id, "quantity": quantity, "inputs": inputs })
}

async fn produced(app: &TestApp, token: &str, body: &Value) -> Value {
    let (status, mut answer) = post(app, "/production-orders", token, body).await;
    assert_eq!(status, 201, "{}: {answer}", app.engine);
    assert_eq!(answer["warnings"], json!([]));
    answer["operation"].take()
}

async fn refused(
    app: &TestApp,
    token: &str,
    body: &Value,
    (expected, code, line): (u16, &str, Option<u64>),
) -> String {
    let before = operations(app, token).await.len();
    let (status, answer) = post(app, "/production-orders", token, body).await;
    assert_eq!(
        answer["details"]["line"].as_u64(),
        line,
        "{}: {body} -> {answer}",
        app.engine
    );
    let message = answer["message"].as_str().unwrap().to_owned();
    assert_error(app, (status, answer), expected, code);
    assert_eq!(operations(app, token).await.len(), before, "{}", app.engine);
    message
}

fn line_facts(operation: &Value) -> Vec<(String, String, String, i64)> {
    operation["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            (
                line["production_role"].as_str().unwrap().to_owned(),
                line["product_id"].as_str().unwrap().to_owned(),
                line["quantity"].as_str().unwrap().to_owned(),
                line["cost_base"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn fact(role: &str, id: &str, quantity: &str, cost: i64) -> (String, String, String, i64) {
    (role.to_owned(), id.to_owned(), quantity.to_owned(), cost)
}

async fn report_in(app: &TestApp, token: &str, name: &str, period: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/{name}?{period}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body
}

async fn report(app: &TestApp, token: &str, name: &str) -> Value {
    report_in(app, token, name, JANUARY).await
}

async fn inventory_value(app: &TestApp, token: &str) -> (i64, i64) {
    let ledger = app
        .store()
        .account_balance(
            &AccountRef::System(SystemAccount::Inventory),
            "2027-01-31".parse().unwrap(),
        )
        .await
        .unwrap();
    let shown = report(app, token, "inventory").await;
    (ledger, shown["total_value"].as_i64().unwrap())
}

type Books = (Vec<(String, i64)>, (i64, i64));

async fn books(app: &TestApp, token: &str, products: &[&str]) -> Books {
    let mut stocks = Vec::new();
    for id in products {
        stocks.push(stock(app, token, id).await);
    }
    (stocks, inventory_value(app, token).await)
}

async fn detail(app: &TestApp, token: &str, operation: &Value) -> Value {
    let id = operation["id"].as_str().unwrap();
    let (status, body) = get(app, &format!("/operations/{id}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operation"].clone()
}

async fn cancel_refused(
    app: &TestApp,
    token: &str,
    operation: &Value,
    date: &str,
    code: &str,
    products: &[&str],
) {
    let before = (
        books(app, token, products).await,
        operations(app, token).await,
    );
    assert_error(app, cancel(app, token, operation, date).await, 409, code);
    let after = (
        books(app, token, products).await,
        operations(app, token).await,
    );
    assert_eq!(after, before, "{}", app.engine);
    assert_eq!(status_of(app, token, operation).await, "active");
}

async fn of_kind(app: &TestApp, token: &str, query: &str) -> Vec<Value> {
    let (status, body) = get(app, &format!("/operations?{query}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operations"].as_array().unwrap().clone()
}

fn ids(list: &[Value]) -> Vec<Value> {
    list.iter()
        .map(|operation| operation["id"].clone())
        .collect()
}

async fn sell(app: &TestApp, token: &str, date: &str, product_id: &str, quantity: &str) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id, "quantity": quantity, "unit_price": 35_000, "tax": "exempt",
        }],
    });
    created(app, "/sales", token, "operation", &body).await
}

async fn buy_on(
    app: &TestApp,
    token: &str,
    date: &str,
    product_id: &str,
    goods: (&str, i64),
) -> Value {
    let (quantity, unit_price) = goods;
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id, "quantity": quantity, "unit_price": unit_price,
            "tax": "exempt",
        }],
    });
    created(app, "/purchases", token, "operation", &body).await
}

async fn layer_left(app: &TestApp, purchase: &Value) -> (String, i64) {
    let mut tx = app.store().begin().await.unwrap();
    let layers = tx
        .layers_for_operation(operation_id(purchase))
        .await
        .unwrap();
    assert_eq!(layers.len(), 1, "{}", app.engine);
    (
        layers[0].qty_remaining.to_string(),
        layers[0].cost_remaining,
    )
}

async fn write_off(
    app: &TestApp,
    token: &str,
    date: &str,
    product_id: &str,
    quantity: &str,
) -> Value {
    let line = json!({
        "product_id": product_id, "kind": "shrinkage", "direction": "out", "quantity": quantity,
    });
    let body = json!({ "date": date, "lines": [line] });
    created(app, "/inventory-adjustments", token, "operation", &body).await
}

#[tokio::test]
async fn order_from_recipe_costs_fifo() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let income = report(&app, &token, "income-statement").await;
        let value = inventory_value(&app, &token).await;
        assert_eq!(value, (202_600, 202_600), "{}", app.engine);

        let operation = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        assert_eq!(operation["kind"], "production");
        assert_eq!(operation["date"], "2027-01-05");
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["contact_id"], Value::Null);
        assert_eq!(operation["movements"], json!([]));
        assert_eq!(
            line_facts(&operation),
            [
                fact("output", &b.cake, "10", 49_700),
                fact("input", &b.flour, "2.5", 4_500),
                fact("input", &b.sugar, "2", 5_200),
                fact("input", &b.egg, "30", 9_000),
                fact("input", &b.butter, "1250", 27_500),
                fact("input", &b.milk, "1.25", 3_500),
            ],
            "{}",
            app.engine
        );
        for line in operation["lines"].as_array().unwrap() {
            for field in ["subtotal", "tax", "total", "subtotal_base", "tax_base"] {
                assert_eq!(line[field], 0, "{field}: {line}");
            }
            assert_eq!(line["treatment"], "exempt");
        }
        let entry: Vec<(&str, i64, i64)> = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| {
                (
                    line["account"].as_str().unwrap(),
                    line["debit"].as_i64().unwrap(),
                    line["credit"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            entry,
            [
                ("inventory", 49_700, 0),
                ("inventory", 0, 4_500),
                ("inventory", 0, 5_200),
                ("inventory", 0, 9_000),
                ("inventory", 0, 27_500),
                ("inventory", 0, 3_500),
            ],
            "{}",
            app.engine
        );
        assert_eq!(net(&operation, "inventory"), 0);
        assert_eq!(
            consumptions(&app, &operation).await,
            [
                (1, "2.5".to_owned(), 4_500),
                (2, "2".to_owned(), 5_200),
                (3, "30".to_owned(), 9_000),
                (4, "1250".to_owned(), 27_500),
                (5, "1.25".to_owned(), 3_500),
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            stock(&app, &token, &b.cake).await,
            ("10".to_owned(), 49_700)
        );
        assert_eq!(
            stock(&app, &token, &b.flour).await,
            ("22.5".to_owned(), 40_500)
        );
        assert_eq!(
            report(&app, &token, "income-statement").await,
            income,
            "{}",
            app.engine
        );
        assert_eq!(inventory_value(&app, &token).await, value, "{}", app.engine);
    }
}

#[tokio::test]
async fn actual_quantities_absorb_normal_waste() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let value = inventory_value(&app, &token).await;
        let used = |id: &str, quantity: &str, unit: Option<&str>| ProductionInput {
            product_id: id.parse().unwrap(),
            quantity: Quantity::parse(quantity).unwrap(),
            unit: unit.map(str::to_owned),
        };
        let request = ProductionRequest {
            date: "2027-01-06".parse().unwrap(),
            memo: Some(" Pedido de Ana ".into()),
            product_id: b.cake.parse().unwrap(),
            quantity: Quantity::parse("4").unwrap(),
            inputs: Some(vec![
                used(&b.flour, "1.1", Some("kg")),
                used(&b.sugar, "800", Some("g")),
                used(&b.egg, "12", None),
                used(&b.butter, "0.5", Some("kg")),
                used(&b.milk, "500", Some("mL")),
            ]),
        };
        let body = serde_json::to_value(&request).unwrap();
        let (status, answer) = post(&app, "/production-orders", &token, &body).await;
        assert_eq!(status, 201, "{}: {answer}", app.engine);
        let typed: PostedOperationResponse = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(serde_json::to_value(&typed).unwrap(), answer);
        assert_eq!(answer["operation"]["memo"], "Pedido de Ana");
        assert_eq!(
            line_facts(&answer["operation"]),
            [
                fact("output", &b.cake, "4", 20_060),
                fact("input", &b.flour, "1.1", 1_980),
                fact("input", &b.sugar, "0.8", 2_080),
                fact("input", &b.egg, "12", 3_600),
                fact("input", &b.butter, "500", 11_000),
                fact("input", &b.milk, "0.5", 1_400),
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            stock(&app, &token, &b.cake).await,
            ("14".to_owned(), 69_760)
        );
        assert_eq!(inventory_value(&app, &token).await, value);
    }
}

#[tokio::test]
async fn insufficient_flour_names_the_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let expected = (409, "insufficient_stock", Some(0));
        let body = order("2027-01-06", &b.cake, "100");
        let message = refused(&app, &token, &body, expected).await;
        assert_eq!(message, "insufficient stock for Harina: 22.5 available");
        assert_eq!(
            stock(&app, &token, &b.cake).await,
            ("10".to_owned(), 49_700)
        );
        assert_eq!(
            stock(&app, &token, &b.flour).await,
            ("22.5".to_owned(), 40_500)
        );
    }
}

#[tokio::test]
async fn order_before_purchase_is_at_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let expected = (409, "insufficient_stock_at_date", Some(0));
        refused(&app, &token, &order("2027-01-03", &b.cake, "10"), expected).await;
    }
}

#[tokio::test]
async fn cake_sale_before_its_order_is_at_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let mut sale = json!({
            "date": "2027-01-04",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": b.cake, "quantity": "1", "unit_price": 35_000, "tax": "exempt",
            }],
        });
        let answer = post(&app, "/sales", &token, &sale).await;
        assert_error(&app, answer, 409, "insufficient_stock_at_date");
        sale["date"] = json!("2027-01-05");
        let sold = created(&app, "/sales", &token, "operation", &sale).await;
        assert_eq!(sold["lines"][0]["cost_base"], 4_970, "{}", app.engine);
        assert_eq!(sold["lines"][0].get("production_role"), None);
    }
}

#[tokio::test]
async fn one_cake_of_a_three_cake_recipe() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let salt = add(&app, &token, "Sal", "raw_material", "kg").await;
        buy(&app, &token, &[(&flour, "1", 1_000), (&salt, "1", 1_000)]).await;
        save_recipe(&app, &token, &cake, "3", &[input(&flour, "500", "g")]).await;
        let operation = produced(&app, &token, &order("2027-01-05", &cake, "1")).await;
        assert_eq!(
            line_facts(&operation),
            [
                fact("output", &cake, "1", 167),
                fact("input", &flour, "0.167", 167)
            ],
            "{}",
            app.engine
        );
        let lines = [input(&flour, "500", "g"), input(&salt, "1", "g")];
        save_recipe(&app, &token, &cake, "3", &lines).await;
        let expected = (422, "validation_error", Some(1));
        let body = order("2027-01-05", &cake, "1");
        let message = refused(&app, &token, &body, expected).await;
        assert!(message.contains("less than 0.001"), "{message}");
    }
}

#[tokio::test]
async fn order_in_closed_period_is_refused() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let close = json!({ "through": "2027-01-31" });
        let (status, body) = post(&app, "/periods/close", &token, &close).await;
        assert!((200..300).contains(&status), "{}: {body}", app.engine);
        let body = order("2027-01-31", &b.cake, "1");
        refused(&app, &token, &body, (409, "period_closed", None)).await;
        produced(&app, &token, &order("2027-02-01", &b.cake, "1")).await;
    }
}

#[tokio::test]
async fn no_recipe_and_no_inputs_is_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let expected = (422, "validation_error", None);
        let body = order("2027-01-05", &cake, "1");
        let message = refused(&app, &token, &body, expected).await;
        assert_eq!(message, "this product has no recipe; send the inputs");
        let body = order_with("2027-01-05", &cake, "1", &[]);
        let message = refused(&app, &token, &body, expected).await;
        assert!(message.contains("1 to 100"), "{message}");
    }
}

#[tokio::test]
async fn output_must_be_finished_good() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let unknown = Uuid::now_v7().to_string();
        let sugar = [input(&b.sugar, "1", "kg")];
        for (body, reason) in [
            (order_with("2027-01-05", &b.flour, "1", &sugar), "finished"),
            (order("2027-01-05", &b.flour, "1"), "finished"),
            (order("2027-01-05", &unknown, "1"), "does not exist"),
            (order("2027-01-05", &b.cake, "0"), "positive"),
            (order("2027-01-05", &b.cake, "1.5"), "whole"),
        ] {
            let message = refused(&app, &token, &body, (422, "validation_error", None)).await;
            assert!(message.contains(reason), "{message}");
        }
    }
}

#[tokio::test]
async fn output_cannot_be_an_input() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let unknown = Uuid::now_v7().to_string();
        for (second, line, reason) in [
            (input(&b.cake, "1", "pza"), Some(1), "itself"),
            (input(&b.flour, "1", "kg"), Some(1), "only once"),
            (input(&b.sugar, "2.5", "g"), Some(1), "exactly"),
            (input(&unknown, "1", "kg"), None, "does not exist"),
        ] {
            let inputs = [input(&b.flour, "1", "kg"), second];
            let body = order_with("2027-01-05", &b.cake, "1", &inputs);
            let message = refused(&app, &token, &body, (422, "validation_error", line)).await;
            assert!(message.contains(reason), "{message}");
        }
    }
}

#[tokio::test]
async fn zero_cost_inputs_are_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let water = add(&app, &token, "Agua", "raw_material", "L").await;
        let count = |product_id: &str, value: i64| {
            json!({
                "product_id": product_id, "kind": "count", "direction": "in", "quantity": "5",
                "value_base": value,
            })
        };
        let body = json!({
            "date": "2027-01-04", "lines": [count(&water, 0), count(&b.sugar, 100)],
        });
        created(&app, "/inventory-adjustments", &token, "operation", &body).await;
        let free = input(&water, "1", "L");
        let body = order_with("2027-01-05", &b.cake, "1", std::slice::from_ref(&free));
        let message = refused(&app, &token, &body, (422, "validation_error", None)).await;
        assert_eq!(message, "the inputs have no cost to carry");
        assert_eq!(stock(&app, &token, &water).await, ("5".to_owned(), 0));

        let inputs = [free, input(&b.flour, "1", "kg")];
        let body = order_with("2027-01-05", &b.cake, "1", &inputs);
        let operation = produced(&app, &token, &body).await;
        assert_eq!(operation["lines"].as_array().unwrap().len(), 3);
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(stock(&app, &token, &water).await, ("4".to_owned(), 0));

        cancelled(&app, &token, &operation, "2027-02-03").await;
        assert_eq!(stock(&app, &token, &water).await, ("5".to_owned(), 0));
        assert_eq!(
            stock(&app, &token, &b.flour).await,
            ("25".to_owned(), 45_000)
        );
        assert_eq!(stock(&app, &token, &b.cake).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn serial_products_are_refused() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let numbered = add_serial(&app, &token, "Pastel numerado", "finished_good").await;
        let topper = add_serial(&app, &token, "Adorno", "raw_material").await;
        let flour = input(&b.flour, "1", "kg");
        let output = order_with("2027-01-05", &numbered, "1", std::slice::from_ref(&flour));
        let used = [flour, input(&topper, "1", "pza")];
        let used = order_with("2027-01-05", &b.cake, "1", &used);
        for (body, line) in [(output, None), (used, Some(1))] {
            let message = refused(&app, &token, &body, (422, "validation_error", line)).await;
            assert!(message.contains("serial-tracked"), "{message}");
        }
    }
}

#[tokio::test]
async fn concurrent_orders_never_oversell() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        buy(&app, &token, &[(&flour, "1", 1_800)]).await;
        let body = order_with("2027-01-05", &cake, "1", &[input(&flour, "1", "kg")]);
        let (first, second) = tokio::join!(
            post(&app, "/production-orders", &token, &body),
            post(&app, "/production-orders", &token, &body)
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [201, 409], "{}: {first:?} {second:?}", app.engine);
        let loser = if first.0 == 409 { first } else { second };
        assert_error(&app, loser, 409, "insufficient_stock");
        assert_eq!(stock(&app, &token, &flour).await, ("0".to_owned(), 0));
        assert_eq!(stock(&app, &token, &cake).await, ("1".to_owned(), 1_800));
    }
}

#[tokio::test]
async fn an_order_uses_one_version_of_a_recipe_that_changes() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let sugar = add(&app, &token, "Azúcar", "raw_material", "kg").await;
        buy(&app, &token, &[(&flour, "9", 100), (&sugar, "9", 100)]).await;
        let with_flour = [input(&flour, "1", "kg")];
        let with_sugar = [input(&sugar, "2", "kg")];
        save_recipe(&app, &token, &cake, "1", &with_flour).await;
        let body = order("2027-01-05", &cake, "1");
        let changes = async {
            for lines in [&with_sugar, &with_flour, &with_sugar, &with_flour] {
                save_recipe(&app, &token, &cake, "1", lines).await;
            }
        };
        let (first, second, third, ()) = tokio::join!(
            produced(&app, &token, &body),
            produced(&app, &token, &body),
            produced(&app, &token, &body),
            changes
        );
        for operation in [first, second, third] {
            let used = line_facts(&operation).remove(1);
            assert!(
                used == fact("input", &flour, "1", 100) || used == fact("input", &sugar, "2", 200),
                "{}: {used:?}",
                app.engine
            );
        }
    }
}

#[tokio::test]
async fn viewer_cannot_produce() {
    for app in engines().await {
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let b = bakery(&app, &bookkeeper).await;
        let body = order("2027-01-05", &b.cake, "1");
        refused(&app, &viewer, &body, (403, "forbidden", None)).await;
        produced(&app, &bookkeeper, &body).await;
    }
}

#[tokio::test]
async fn an_order_needs_a_signed_in_user() {
    for app in engines().await {
        app.owner_token().await;
        let body = order("2027-01-05", &Uuid::now_v7().to_string(), "1");
        let answer = post(&app, "/production-orders", "not-a-token", &body).await;
        assert_error(&app, answer, 401, "unauthenticated");
    }
}

#[tokio::test]
async fn the_openapi_document_describes_production_orders() {
    for app in engines().await {
        let (_, document) = get(&app, "/openapi.json", "").await;
        let post = &document["paths"]["/api/v1/production-orders"]["post"];
        assert_eq!(post["tags"], json!(["production"]), "{}", app.engine);
        assert_eq!(post["security"], json!([{ "bearer": [] }]));
        for status in ["201", "401", "403", "409", "422", "500"] {
            assert!(post["responses"][status].is_object(), "{status}");
        }
        let conflicts = post["responses"]["409"]["description"].as_str().unwrap();
        for code in [
            "`period_closed`",
            "`insufficient_stock`",
            "`insufficient_stock_at_date`",
            "`not_initialized`",
        ] {
            assert!(conflicts.contains(code), "{code}");
        }
        let request = &document["components"]["schemas"]["ProductionRequest"];
        let mut fields: Vec<&str> = request["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|field| field.as_str().unwrap())
            .collect();
        fields.sort_unstable();
        assert_eq!(fields, ["date", "product_id", "quantity"]);
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|tag| tag["name"] == "production"));
    }
}

#[tokio::test]
async fn cancel_untouched_order_restores_stock() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let before = books(&app, &token, &b.products()).await;
        assert_eq!(before.1, (202_600, 202_600), "{}", app.engine);
        let income = report(&app, &token, "income-statement").await;
        let placed = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        assert_eq!(
            stock(&app, &token, &b.cake).await,
            ("10".to_owned(), 49_700)
        );

        let cancellation = cancelled(&app, &token, &placed, "2027-02-03").await;
        assert_eq!(cancellation["date"], "2027-01-05");
        assert_eq!(cancellation["entry"]["lines"].as_array().unwrap().len(), 6);
        assert_eq!(
            books(&app, &token, &b.products()).await,
            before,
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &b.cake).await, ("0".to_owned(), 0));
        assert_eq!(
            report(&app, &token, "income-statement").await,
            income,
            "{}",
            app.engine
        );
        let mut tx = app.store().begin().await.unwrap();
        let output = tx
            .layers_for_operation(operation_id(&placed))
            .await
            .unwrap();
        assert_eq!(output.len(), 1, "{}", app.engine);
        assert!(!output[0].active, "{}", app.engine);
        drop(tx);

        let again = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        assert_eq!(line_facts(&again), line_facts(&placed), "{}", app.engine);
    }
}

#[tokio::test]
async fn cancel_after_a_sale_is_layer_consumed() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let before = books(&app, &token, &b.products()).await;
        let placed = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let sale = sell(&app, &token, "2027-01-06", &b.cake, "1").await;
        assert_eq!(stock(&app, &token, &b.cake).await, ("9".to_owned(), 44_730));

        let date = "2027-02-03";
        cancel_refused(&app, &token, &placed, date, "layer_consumed", &b.products()).await;
        cancelled(&app, &token, &sale, date).await;
        cancelled(&app, &token, &placed, date).await;
        assert_eq!(
            books(&app, &token, &b.products()).await,
            before,
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn cancel_after_a_writeoff_is_layer_consumed() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let before = books(&app, &token, &b.products()).await;
        let placed = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let writeoff = write_off(&app, &token, "2027-01-06", &b.cake, "1").await;
        assert_eq!(stock(&app, &token, &b.cake).await, ("9".to_owned(), 44_730));

        let date = "2027-02-03";
        cancel_refused(&app, &token, &placed, date, "layer_consumed", &b.products()).await;
        cancelled(&app, &token, &writeoff, date).await;
        cancelled(&app, &token, &placed, date).await;
        assert_eq!(
            books(&app, &token, &b.products()).await,
            before,
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn cancel_purchase_used_by_an_order_is_layer_consumed() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let placed = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let purchases = of_kind(&app, &token, "kind=purchase").await;
        assert_eq!(purchases.len(), 1, "{}", app.engine);
        let purchase = detail(&app, &token, &purchases[0]).await;

        let date = "2027-02-03";
        cancel_refused(
            &app,
            &token,
            &purchase,
            date,
            "layer_consumed",
            &b.products(),
        )
        .await;
        cancelled(&app, &token, &placed, date).await;
        cancelled(&app, &token, &purchase, date).await;
        assert_eq!(
            inventory_value(&app, &token).await,
            (0, 0),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn cancel_order_of_closed_month_posts_in_open_period() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let before = books(&app, &token, &b.products()).await;
        let placed = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let close = json!({ "through": "2027-01-31" });
        let (status, body) = post(&app, "/periods/close", &token, &close).await;
        assert!((200..300).contains(&status), "{}: {body}", app.engine);
        let income = report(&app, &token, "income-statement").await;
        let inventory = report(&app, &token, "inventory").await;
        let stocked = books(&app, &token, &b.products()).await;

        for date in ["2027-01-31", "2027-01-05"] {
            let code = "period_closed";
            cancel_refused(&app, &token, &placed, date, code, &b.products()).await;
        }
        let cancellation = cancelled(&app, &token, &placed, "2027-02-03").await;
        assert_eq!(cancellation["date"], "2027-02-03");
        assert_eq!(cancellation["entry"]["date"], "2027-02-03");

        assert_eq!(
            report(&app, &token, "income-statement").await,
            income,
            "{}",
            app.engine
        );
        assert_eq!(
            report(&app, &token, "inventory").await,
            inventory,
            "{}",
            app.engine
        );
        let after = books(&app, &token, &b.products()).await;
        assert_eq!(after, (before.0, stocked.1), "{}", app.engine);
        let in_february = "period=month&year=2027&month=2";
        let shown = report_in(&app, &token, "inventory", in_february).await;
        assert_eq!(shown["total_value"], 202_600, "{}", app.engine);
        let ledger = app
            .store()
            .account_balance(
                &AccountRef::System(SystemAccount::Inventory),
                "2027-02-28".parse().unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ledger, 202_600, "{}", app.engine);
    }
}

#[tokio::test]
async fn list_operations_by_production_kind() {
    for app in engines().await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let first = produced(&app, &token, &order("2027-01-05", &b.cake, "10")).await;
        let second = produced(&app, &token, &order("2027-01-06", &b.cake, "2")).await;

        let listed = of_kind(&app, &token, "kind=production").await;
        assert_eq!(
            ids(&listed),
            [second["id"].clone(), first["id"].clone()],
            "{}",
            app.engine
        );
        for operation in &listed {
            assert_eq!(operation["kind"], "production");
            assert_eq!(operation["status"], "active");
            assert_eq!(operation["contact_id"], Value::Null);
        }
        assert_eq!(listed[0]["date"], "2027-01-06");
        assert_eq!(of_kind(&app, &token, "kind=purchase").await.len(), 1);

        cancelled(&app, &token, &first, "2027-02-03").await;
        let all = of_kind(&app, &token, "kind=production").await;
        assert_eq!(all.len(), 2, "{}", app.engine);
        let active = of_kind(&app, &token, "kind=production&status=active").await;
        assert_eq!(ids(&active), [second["id"].clone()], "{}", app.engine);
        let voided = of_kind(&app, &token, "kind=production&status=cancelled").await;
        assert_eq!(ids(&voided), [first["id"].clone()], "{}", app.engine);
        let reversals = of_kind(&app, &token, "kind=cancellation").await;
        assert_eq!(reversals.len(), 1, "{}", app.engine);
        assert_eq!(reversals[0]["cancels_id"], first["id"]);
    }
}

#[tokio::test]
async fn an_order_draws_from_layers_up_to_its_date() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let mut layers = Vec::new();
        layers.push(buy_on(&app, &token, "2027-01-02", &flour, ("2", 1_001)).await);
        layers.push(buy_on(&app, &token, "2027-01-04", &flour, ("3", 1_333)).await);
        layers.push(buy_on(&app, &token, "2027-01-10", &flour, ("5", 2_001)).await);
        let value = inventory_value(&app, &token).await;
        assert_eq!(value, (16_006, 16_006), "{}", app.engine);

        let used = [input(&flour, "3.5", "kg")];
        let body = order_with("2027-01-06", &cake, "1", &used);
        let first = produced(&app, &token, &body).await;
        assert_eq!(
            line_facts(&first),
            [
                fact("output", &cake, "1", 4_002),
                fact("input", &flour, "3.5", 4_002)
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            consumptions(&app, &first).await,
            [(1, "2".to_owned(), 2_002), (1, "1.5".to_owned(), 2_000)],
            "{}",
            app.engine
        );
        assert_eq!(net(&first, "inventory"), 0);
        assert_eq!(
            stock(&app, &token, &flour).await,
            ("6.5".to_owned(), 12_004)
        );
        assert_eq!(inventory_value(&app, &token).await, value, "{}", app.engine);

        let more = order_with("2027-01-06", &cake, "1", &[input(&flour, "2", "kg")]);
        let expected = (409, "insufficient_stock_at_date", Some(0));
        let message = refused(&app, &token, &more, expected).await;
        assert_eq!(
            message,
            "insufficient stock for Harina on 2027-01-06: 1.5 available"
        );

        let used = [input(&flour, "3", "kg")];
        let body = order_with("2027-01-10", &cake, "1", &used);
        let second = produced(&app, &token, &body).await;
        assert_eq!(
            line_facts(&second),
            [
                fact("output", &cake, "1", 5_001),
                fact("input", &flour, "3", 5_001)
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            consumptions(&app, &second).await,
            [(1, "1.5".to_owned(), 1_999), (1, "1.5".to_owned(), 3_002)],
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &flour).await, ("3.5".to_owned(), 7_003));
        assert_eq!(stock(&app, &token, &cake).await, ("2".to_owned(), 9_003));
        assert_eq!(inventory_value(&app, &token).await, value, "{}", app.engine);

        cancelled(&app, &token, &first, "2027-02-03").await;
        assert_eq!(
            [
                layer_left(&app, &layers[0]).await,
                layer_left(&app, &layers[1]).await,
                layer_left(&app, &layers[2]).await,
            ],
            [
                ("2".to_owned(), 2_002),
                ("1.5".to_owned(), 2_000),
                ("3.5".to_owned(), 7_003)
            ],
            "{}",
            app.engine
        );
        cancelled(&app, &token, &second, "2027-02-03").await;
        assert_eq!(
            [
                layer_left(&app, &layers[0]).await,
                layer_left(&app, &layers[1]).await,
                layer_left(&app, &layers[2]).await,
            ],
            [
                ("2".to_owned(), 2_002),
                ("3".to_owned(), 3_999),
                ("5".to_owned(), 10_005)
            ],
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &cake).await, ("0".to_owned(), 0));
        assert_eq!(inventory_value(&app, &token).await, value, "{}", app.engine);
    }
}

#[tokio::test]
async fn an_order_can_use_the_goods_of_another_order() {
    for app in engines_at(february()).await {
        let token = app.owner_token().await;
        let icing = add(&app, &token, "Betún", "finished_good", "kg").await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let sugar = add(&app, &token, "Azúcar", "raw_material", "kg").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        buy_on(&app, &token, "2027-01-02", &sugar, ("10", 2_000)).await;
        buy_on(&app, &token, "2027-01-02", &flour, ("1", 1_800)).await;
        let all = [
            icing.as_str(),
            cake.as_str(),
            sugar.as_str(),
            flour.as_str(),
        ];
        let before = books(&app, &token, &all).await;
        assert_eq!(before.1, (21_800, 21_800), "{}", app.engine);

        let body = order_with("2027-01-05", &icing, "2", &[input(&sugar, "2", "kg")]);
        let made_icing = produced(&app, &token, &body).await;
        let used = [input(&icing, "1", "kg"), input(&flour, "1", "kg")];
        let body = order_with("2027-01-06", &cake, "1", &used);
        let made_cake = produced(&app, &token, &body).await;
        assert_eq!(
            line_facts(&made_cake),
            [
                fact("output", &cake, "1", 3_800),
                fact("input", &icing, "1", 2_000),
                fact("input", &flour, "1", 1_800)
            ],
            "{}",
            app.engine
        );
        let stocked = books(&app, &token, &all).await;
        assert_eq!(
            stocked.0,
            [
                ("1".to_owned(), 2_000),
                ("1".to_owned(), 3_800),
                ("8".to_owned(), 16_000),
                ("0".to_owned(), 0)
            ],
            "{}",
            app.engine
        );
        assert_eq!(stocked.1, before.1, "{}", app.engine);

        let date = "2027-02-03";
        cancel_refused(&app, &token, &made_icing, date, "layer_consumed", &all).await;
        cancelled(&app, &token, &made_cake, date).await;
        assert_eq!(
            stock(&app, &token, &icing).await,
            ("2".to_owned(), 4_000),
            "{}",
            app.engine
        );
        cancelled(&app, &token, &made_icing, date).await;
        assert_eq!(books(&app, &token, &all).await, before, "{}", app.engine);
    }
}

fn counted(date: &str, water: &str, sugar: &str, value: i64) -> Value {
    let line = |product_id: &str, value: i64| {
        json!({
            "product_id": product_id, "kind": "count", "direction": "in", "quantity": "5",
            "value_base": value,
        })
    };
    json!({ "date": date, "lines": [line(water, value), line(sugar, 100)] })
}

#[tokio::test]
async fn free_ingredients_get_a_cost_by_cancelling_their_adjustment() {
    for (closed, used) in [(false, false), (true, false), (false, true)] {
        for app in engines_at(february()).await {
            let token = app.owner_token().await;
            let b = bakery(&app, &token).await;
            let water = add(&app, &token, "Agua", "raw_material", "L").await;
            let path = "/inventory-adjustments";
            let free = counted("2027-01-04", &water, &b.sugar, 0);
            let free = created(&app, path, &token, "operation", &free).await;
            let (asked, posted, day) = if closed {
                ("2027-02-03", "2027-02-03", "2027-02-04")
            } else {
                ("2027-02-03", "2027-01-04", "2027-01-05")
            };
            let order = order_with(day, &b.cake, "1", &[input(&water, "1", "L")]);
            if used {
                let inputs = [input(&water, "1", "L"), input(&b.flour, "1", "kg")];
                let mixed = produced(&app, &token, &order_with(day, &b.cake, "1", &inputs)).await;
                let response = cancel(&app, &token, &free, asked).await;
                assert_error(&app, response, 409, "layer_consumed");
                cancelled(&app, &token, &mixed, asked).await;
            }
            if closed {
                let through = json!({ "through": "2027-01-31" });
                let (status, body) = post(&app, "/periods/close", &token, &through).await;
                assert_eq!(status, 200, "{}: {body}", app.engine);
            }
            refused(&app, &token, &order, (422, "validation_error", None)).await;

            let cancellation = cancelled(&app, &token, &free, asked).await;
            assert_eq!(cancellation["date"], posted, "{}", app.engine);
            let costed = counted(posted, &water, &b.sugar, 500);
            created(&app, path, &token, "operation", &costed).await;
            let made = produced(&app, &token, &order).await;
            assert_eq!(made["lines"][0]["cost_base"], 100, "{}", app.engine);
        }
    }
}

#[tokio::test]
async fn a_free_opening_is_redone_only_before_other_operations() {
    for busy in [false, true] {
        for app in engines().await {
            let token = app.owner_token().await;
            let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
            let water = add(&app, &token, "Agua", "raw_material", "L").await;
            let bank = account(&app, &token, "Banco", "MXN").await;
            let opening = |cost: i64| {
                json!({
                    "date": "2026-12-31",
                    "money": [{ "money_account_id": bank, "amount": 1_000 }],
                    "inventory": [{ "product_id": water, "quantity": "5", "cost_base": cost }],
                })
            };
            let free = created(&app, "/opening", &token, "operation", &opening(0)).await;
            let order = order_with("2027-01-05", &cake, "1", &[input(&water, "1", "L")]);
            refused(&app, &token, &order, (422, "validation_error", None)).await;
            if busy {
                let money =
                    json!({ "date": "2027-01-02", "money_account_id": bank, "amount": 500 });
                created(&app, "/owner-contributions", &token, "operation", &money).await;
            }
            cancelled(&app, &token, &free, "2026-12-31").await;
            let again = post(&app, "/opening", &token, &opening(500)).await;
            if busy {
                assert_error(&app, again, 409, "opening_exists");
            } else {
                assert_eq!(again.0, 201, "{}: {}", app.engine, again.1);
                let made = produced(&app, &token, &order).await;
                assert_eq!(made["lines"][0]["cost_base"], 100, "{}", app.engine);
            }
        }
    }
}

#[tokio::test]
async fn a_purchase_brings_free_goods_only_through_a_full_discount() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let water = add(&app, &token, "Agua", "raw_material", "L").await;
        let purchase = |price: i64| {
            json!({
                "date": "2027-01-04", "currency": "MXN", "payment": { "type": "credit" },
                "lines": [{ "product_id": water, "quantity": "5", "unit_price": price, "tax": "exempt" }],
            })
        };
        let response = post(&app, "/purchases", &token, &purchase(0)).await;
        assert_error(&app, response, 422, "validation_error");
        let bought = created(&app, "/purchases", &token, "operation", &purchase(100)).await;
        let discount = json!({
            "date": "2027-01-04", "operation_id": bought["id"],
            "lines": [{ "source_line_no": 0, "subtotal": 500 }],
        });
        let gift = created(&app, "/purchase-discounts", &token, "operation", &discount).await;
        let order = order_with("2027-01-05", &cake, "1", &[input(&water, "1", "L")]);
        refused(&app, &token, &order, (422, "validation_error", None)).await;
        cancelled(&app, &token, &gift, "2027-01-04").await;
        let made = produced(&app, &token, &order).await;
        assert_eq!(made["lines"][0]["cost_base"], 100, "{}", app.engine);
    }
}
