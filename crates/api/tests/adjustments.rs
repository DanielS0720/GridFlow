mod common;

use common::{
    TestApp, assert_error, consumptions, created, engines, get, net, operation_id, operations,
    patch, post, product, serial_movements, serial_statuses, stock, vat16,
};
use gridflow_store::AdjustmentKind;
use serde_json::{Value, json};

async fn buy(
    app: &TestApp,
    token: &str,
    product_id: &str,
    quantity: &str,
    unit_price: i64,
    date: &str,
) {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": quantity, "unit_price": unit_price, "tax": "exempt" }],
    });
    created(app, "/purchases", token, "operation", &body).await;
}

async fn buy_serials(
    app: &TestApp,
    token: &str,
    product_id: &str,
    unit_price: i64,
    serials: Value,
) {
    let quantity = serials.as_array().unwrap().len().to_string();
    let body = json!({
        "date": "2027-01-10",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id, "quantity": quantity, "unit_price": unit_price,
            "tax": "exempt", "serials": serials,
        }],
    });
    created(app, "/purchases", token, "operation", &body).await;
}

fn adjustment(lines: Value) -> Value {
    json!({ "date": "2027-02-01", "lines": lines })
}

fn out_line(product_id: &str, kind: &str, quantity: &str) -> Value {
    json!({ "product_id": product_id, "kind": kind, "direction": "out", "quantity": quantity })
}

fn in_line(product_id: &str, quantity: &str, value_base: i64) -> Value {
    json!({
        "product_id": product_id, "kind": "count", "direction": "in", "quantity": quantity,
        "value_base": value_base,
    })
}

fn serial_out(product_id: &str, kind: &str, serials: Value) -> Value {
    let quantity = serials.as_array().unwrap().len().to_string();
    json!({
        "product_id": product_id, "kind": kind, "direction": "out", "quantity": quantity,
        "serials": serials,
    })
}

fn serial_in(product_id: &str, serials: Value, value_base: i64) -> Value {
    let quantity = serials.as_array().unwrap().len().to_string();
    json!({
        "product_id": product_id, "kind": "count", "direction": "in", "quantity": quantity,
        "value_base": value_base, "serials": serials,
    })
}

async fn recorded_kinds(app: &TestApp, operation: &Value) -> Vec<Option<AdjustmentKind>> {
    app.store()
        .operation_detail(operation_id(operation))
        .await
        .unwrap()
        .lines
        .iter()
        .map(|line| line.adjustment_kind)
        .collect()
}

async fn adjustments_count(app: &TestApp, token: &str) -> usize {
    let (status, body) = get(app, "/operations?kind=inventory_adjustment", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operations"].as_array().unwrap().len()
}

async fn serial_costs(app: &TestApp, token: &str, product_id: &str) -> Vec<(String, i64)> {
    let (status, body) = get(app, &format!("/products/{product_id}/serials"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["serials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["serial"].as_str().unwrap().to_owned(),
                s["cost"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn entry_len(operation: &Value) -> usize {
    operation["entry"]["lines"].as_array().unwrap().len()
}

fn assert_balanced(operation: &Value) {
    let lines = operation["entry"]["lines"].as_array().unwrap();
    let debit: i64 = lines.iter().map(|l| l["debit"].as_i64().unwrap()).sum();
    let credit: i64 = lines.iter().map(|l| l["credit"].as_i64().unwrap()).sum();
    assert_eq!(debit, credit);
}

#[tokio::test]
async fn shrinkage_goes_to_shrinkage_account() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;
        buy(&app, &token, &cable, "10", 1200, "2027-01-06").await;

        let body = json!({
            "date": "2027-02-01",
            "memo": "Damaged in transit",
            "lines": [out_line(&cable, "shrinkage", "8")],
        });
        let (status, response) = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "inventory_adjustment");
        assert_eq!(operation["date"], "2027-02-01");
        assert_eq!(operation["memo"], "Damaged in transit");
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(operation["contact_id"], Value::Null);
        assert_eq!(operation["status"], "active");
        assert_eq!(net(operation, "shrinkage"), 6_100, "{}", app.engine);
        assert_eq!(net(operation, "inventory"), -6_100);
        assert_eq!(net(operation, "other_expenses"), 0);
        assert_eq!(entry_len(operation), 2);
        let line = &operation["lines"][0];
        assert_eq!(line["cost_base"], 6_100);
        assert_eq!(line["quantity"], "8");
        assert_eq!(line["product_id"], cable);
        assert_eq!(line["subtotal_base"], 0);
        assert_eq!(line["tax_base"], 0);
        assert_eq!(
            recorded_kinds(&app, operation).await,
            vec![Some(AdjustmentKind::Shrinkage)]
        );
        assert_eq!(
            consumptions(&app, operation).await,
            vec![(0, "5".to_owned(), 2_500), (0, "3".to_owned(), 3_600)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("7".to_owned(), 8_400));
        let id = operation["id"].as_str().unwrap();
        let (status, detail) = get(&app, &format!("/operations/{id}"), &token).await;
        assert_eq!(status, 200, "{}: {detail}", app.engine);
        assert_eq!(&detail["operation"], operation);
        assert_eq!(adjustments_count(&app, &token).await, 1);
    }
}

#[tokio::test]
async fn count_shortage_goes_to_other_expenses() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "4", 2500, "2027-01-05").await;

        let body = adjustment(json!([out_line(&cable, "count", "1.5")]));
        let (status, response) = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "inventory_adjustment");
        assert_eq!(net(operation, "other_expenses"), 3_750, "{}", app.engine);
        assert_eq!(net(operation, "inventory"), -3_750);
        assert_eq!(net(operation, "shrinkage"), 0);
        assert_eq!(net(operation, "other_income"), 0);
        assert_eq!(entry_len(operation), 2);
        let expense = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["account"] == "other_expenses")
            .unwrap();
        assert_eq!(expense["category_id"], Value::Null);
        assert_eq!(operation["lines"][0]["cost_base"], 3_750);
        assert_eq!(operation["lines"][0]["quantity"], "1.5");
        assert_eq!(
            recorded_kinds(&app, operation).await,
            vec![Some(AdjustmentKind::Count)]
        );
        assert_eq!(
            consumptions(&app, operation).await,
            vec![(0, "1.5".to_owned(), 3_750)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("2.5".to_owned(), 6_250));
    }
}

#[tokio::test]
async fn count_surplus_creates_layer_and_other_income() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;

        let body = adjustment(json!([in_line(&cable, "3", 4_500)]));
        let (status, response) = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "inventory_adjustment");
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(net(operation, "inventory"), 4_500, "{}", app.engine);
        assert_eq!(net(operation, "other_income"), -4_500);
        assert_eq!(net(operation, "other_expenses"), 0);
        assert_eq!(net(operation, "shrinkage"), 0);
        assert_eq!(entry_len(operation), 2);
        let line = &operation["lines"][0];
        assert_eq!(line["quantity"], "3");
        assert_eq!(line["subtotal_base"], 4_500);
        assert_eq!(line["total"], 4_500);
        assert_eq!(line["tax"], 0);
        assert_eq!(line["cost_base"], 0);
        assert_eq!(
            recorded_kinds(&app, operation).await,
            vec![Some(AdjustmentKind::Count)]
        );
        assert!(consumptions(&app, operation).await.is_empty());
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 4_500));

        let sale = json!({
            "date": "2027-02-02",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 2000, "tax": vat16() }],
        });
        let sold = created(&app, "/sales", &token, "operation", &sale).await;
        assert_eq!(sold["lines"][0]["cost_base"], 3_000, "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 1_500));
    }
}

#[tokio::test]
async fn shrinkage_in_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;

        let body = adjustment(json!([{
            "product_id": cable, "kind": "shrinkage", "direction": "in", "quantity": "1",
            "value_base": 500,
        }]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &token, &body).await,
            422,
            "validation_error",
        );
        let without_value = adjustment(json!([{
            "product_id": cable, "kind": "shrinkage", "direction": "in", "quantity": "1",
        }]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &token, &without_value).await,
            422,
            "validation_error",
        );
        assert_eq!(adjustments_count(&app, &token).await, 0, "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));
    }
}

#[tokio::test]
async fn out_more_than_stock() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;

        let body = adjustment(json!([out_line(&cable, "shrinkage", "6")]));
        let response = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(
            response.1["message"], "insufficient stock for Cable: 5 available",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock");

        let body = adjustment(json!([
            out_line(&cable, "shrinkage", "3"),
            out_line(&cable, "count", "3"),
        ]));
        let response = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(
            response.1["message"],
            "insufficient stock for Cable: 2 available"
        );
        assert_error(&app, response, 409, "insufficient_stock");

        let nothing = product(&app, &token, "Nothing", false).await;
        let body = adjustment(json!([out_line(&nothing, "count", "1")]));
        let response = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(
            response.1["message"],
            "insufficient stock for Nothing: 0 available"
        );
        assert_error(&app, response, 409, "insufficient_stock");

        assert_eq!(adjustments_count(&app, &token).await, 0, "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));
        let all = adjustment(json!([out_line(&cable, "shrinkage", "5")]));
        let operation = created(&app, "/inventory-adjustments", &token, "operation", &all).await;
        assert_eq!(net(&operation, "shrinkage"), 2_500, "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn concurrent_adjustments_of_last_unit() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "1", 5000, "2027-01-10").await;
        let body = adjustment(json!([out_line(&cable, "shrinkage", "1")]));

        let (first, second) = tokio::join!(
            post(&app, "/inventory-adjustments", &token, &body),
            post(&app, "/inventory-adjustments", &token, &body)
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [201, 409], "{}: {first:?} {second:?}", app.engine);
        let loser = if first.0 == 409 { first } else { second };
        assert_eq!(
            loser.1["message"],
            "insufficient stock for Cable: 0 available"
        );
        assert_error(&app, loser, 409, "insufficient_stock");
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
        assert_eq!(adjustments_count(&app, &token).await, 1, "{}", app.engine);
    }
}

#[tokio::test]
async fn lines_post_one_entry_and_consume_in_turn() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bolt = product(&app, &token, "Bolt", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;
        buy(&app, &token, &cable, "10", 1200, "2027-01-06").await;

        let body = adjustment(json!([
            out_line(&cable, "shrinkage", "3"),
            in_line(&bolt, "10", 700),
            out_line(&cable, "count", "4"),
        ]));
        let (status, response) = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(net(operation, "shrinkage"), 1_500, "{}", app.engine);
        assert_eq!(net(operation, "other_expenses"), 3_400);
        assert_eq!(net(operation, "other_income"), -700);
        assert_eq!(net(operation, "inventory"), -4_200);
        assert_eq!(entry_len(operation), 6);
        assert_balanced(operation);
        let lines = operation["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["cost_base"], 1_500);
        assert_eq!(lines[1]["cost_base"], 0);
        assert_eq!(lines[1]["subtotal_base"], 700);
        assert_eq!(lines[2]["cost_base"], 3_400);
        assert_eq!(
            consumptions(&app, operation).await,
            vec![
                (0, "3".to_owned(), 1_500),
                (2, "2".to_owned(), 1_000),
                (2, "2".to_owned(), 2_400),
            ]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("8".to_owned(), 9_600));
        assert_eq!(stock(&app, &token, &bolt).await, ("10".to_owned(), 700));
        assert_eq!(adjustments_count(&app, &token).await, 1);
    }
}

#[tokio::test]
async fn serial_out_and_in() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let cable = product(&app, &token, "Cable", false).await;
        buy_serials(
            &app,
            &token,
            &laptop,
            1000,
            json!(["SN-1", "SN-2", "SN-3", "SN-4"]),
        )
        .await;
        let sale = json!({
            "date": "2027-01-20",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": laptop, "quantity": "1", "unit_price": 5000, "tax": vat16(),
                "serials": ["SN-4"],
            }],
        });
        created(&app, "/sales", &token, "operation", &sale).await;

        let rejected = [
            (
                adjustment(json!([out_line(&laptop, "count", "1")])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_out(&laptop, "count", json!([]))])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([{
                    "product_id": laptop, "kind": "count", "direction": "out", "quantity": "2",
                    "serials": ["SN-1"],
                }])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([{
                    "product_id": laptop, "kind": "count", "direction": "out", "quantity": "1",
                    "serials": ["SN-1", "SN-2"],
                }])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([{
                    "product_id": laptop, "kind": "count", "direction": "out", "quantity": "1.5",
                    "serials": ["SN-1"],
                }])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_out(
                    &laptop,
                    "count",
                    json!(["SN-1", " SN-1 "])
                )])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([
                    serial_out(&laptop, "count", json!(["SN-1"])),
                    serial_out(&laptop, "shrinkage", json!(["SN-1"]))
                ])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_out(&laptop, "count", json!(["  "]))])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_out(&cable, "count", json!(["SN-1"]))])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_in(&cable, json!(["SN-1"]), 100)])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([in_line(&laptop, "1", 100)])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([{
                    "product_id": laptop, "kind": "count", "direction": "in", "quantity": "1",
                    "serials": ["NEW-1"],
                }])),
                422,
                "validation_error",
            ),
            (
                adjustment(json!([serial_out(&laptop, "count", json!(["SN-9"]))])),
                409,
                "serial_unavailable",
            ),
            (
                adjustment(json!([serial_out(&laptop, "shrinkage", json!(["SN-4"]))])),
                409,
                "serial_unavailable",
            ),
            (
                adjustment(json!([serial_out(
                    &laptop,
                    "count",
                    json!(["SN-1", "SN-9"])
                )])),
                409,
                "serial_unavailable",
            ),
            (
                adjustment(json!([serial_in(&laptop, json!(["SN-1"]), 100)])),
                409,
                "serial_taken",
            ),
            (
                adjustment(json!([serial_in(&laptop, json!(["SN-4"]), 100)])),
                409,
                "serial_taken",
            ),
            (
                adjustment(json!([serial_in(&laptop, json!(["NEW-1", "SN-2"]), 100)])),
                409,
                "serial_taken",
            ),
        ];
        for (body, status, code) in rejected {
            let response = post(&app, "/inventory-adjustments", &token, &body).await;
            assert_error(&app, response, status, code);
        }
        assert_eq!(adjustments_count(&app, &token).await, 0, "{}", app.engine);
        assert_eq!(operations(&app, &token).await.len(), 2);
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-2".to_owned(), "in_stock".to_owned()),
                ("SN-3".to_owned(), "in_stock".to_owned()),
                ("SN-4".to_owned(), "sold".to_owned()),
            ]
        );

        let body = adjustment(json!([serial_out(&laptop, "shrinkage", json!([" SN-2 "]))]));
        let operation = created(&app, "/inventory-adjustments", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["cost_base"], 1_000, "{}", app.engine);
        assert_eq!(net(&operation, "shrinkage"), 1_000);
        assert_eq!(net(&operation, "inventory"), -1_000);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 1_000)]
        );
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-2".to_owned(), "written_off".to_owned()),
                ("SN-3".to_owned(), "in_stock".to_owned()),
                ("SN-4".to_owned(), "sold".to_owned()),
            ]
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("2".to_owned(), 2_000));

        let again = adjustment(json!([serial_out(&laptop, "count", json!(["SN-2"]))]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &token, &again).await,
            409,
            "serial_unavailable",
        );
        let mixed = adjustment(json!([serial_out(
            &laptop,
            "count",
            json!(["SN-1", "SN-2"])
        )]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &token, &mixed).await,
            409,
            "serial_unavailable",
        );
        assert_eq!(adjustments_count(&app, &token).await, 1);

        let both = adjustment(json!([serial_out(
            &laptop,
            "count",
            json!(["SN-3", "SN-1"])
        )]));
        let operation = created(&app, "/inventory-adjustments", &token, "operation", &both).await;
        assert_eq!(net(&operation, "other_expenses"), 2_000, "{}", app.engine);
        assert_eq!(net(&operation, "inventory"), -2_000);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 1_000), (0, "out".to_owned(), 1_000)]
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("0".to_owned(), 0));

        let found = adjustment(json!([serial_in(
            &laptop,
            json!([" NEW-1 ", "NEW-2", "NEW-3"]),
            1_000
        )]));
        let operation = created(&app, "/inventory-adjustments", &token, "operation", &found).await;
        assert_eq!(net(&operation, "inventory"), 1_000, "{}", app.engine);
        assert_eq!(net(&operation, "other_income"), -1_000);
        assert_eq!(operation["lines"][0]["subtotal_base"], 1_000);
        assert_eq!(operation["lines"][0]["quantity"], "3");
        let costs = serial_costs(&app, &token, &laptop).await;
        let new: Vec<i64> = costs
            .iter()
            .filter(|(serial, _)| serial.starts_with("NEW-"))
            .map(|(_, cost)| *cost)
            .collect();
        assert_eq!(new.len(), 3);
        assert_eq!(new.iter().sum::<i64>(), 1_000, "{}", app.engine);
        assert!(new.iter().all(|cost| (333..=334).contains(cost)));
        let movements = serial_movements(&app, &operation).await;
        assert_eq!(movements.len(), 3);
        assert!(
            movements
                .iter()
                .all(|(line, direction, _)| *line == 0 && direction == "in")
        );
        assert_eq!(
            movements.iter().map(|(_, _, cost)| *cost).sum::<i64>(),
            1_000
        );
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("NEW-1".to_owned(), "in_stock".to_owned()),
                ("NEW-2".to_owned(), "in_stock".to_owned()),
                ("NEW-3".to_owned(), "in_stock".to_owned()),
                ("SN-1".to_owned(), "written_off".to_owned()),
                ("SN-2".to_owned(), "written_off".to_owned()),
                ("SN-3".to_owned(), "written_off".to_owned()),
                ("SN-4".to_owned(), "sold".to_owned()),
            ]
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("3".to_owned(), 1_000));

        let held = adjustment(json!([serial_in(&laptop, json!(["NEW-1"]), 100)]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &token, &held).await,
            409,
            "serial_taken",
        );
        assert_eq!(adjustments_count(&app, &token).await, 3);

        let reenter = adjustment(json!([serial_in(&laptop, json!(["SN-1"]), 100)]));
        created(
            &app,
            "/inventory-adjustments",
            &token,
            "operation",
            &reenter,
        )
        .await;
        let mut sn1: Vec<(String, String)> = serial_statuses(&app, &token, &laptop)
            .await
            .into_iter()
            .filter(|(serial, _)| serial == "SN-1")
            .collect();
        sn1.sort();
        assert_eq!(
            sn1,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-1".to_owned(), "written_off".to_owned()),
            ],
            "{}",
            app.engine
        );
        assert_eq!(adjustments_count(&app, &token).await, 4);
        assert_eq!(stock(&app, &token, &laptop).await, ("4".to_owned(), 1_100));
    }
}

#[tokio::test]
async fn zero_value_lines_post_no_money() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bolt = product(&app, &token, "Bolt", false).await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy(&app, &token, &cable, "2", 1000, "2027-01-05").await;

        let body = adjustment(json!([
            in_line(&bolt, "4", 0),
            out_line(&cable, "shrinkage", "1"),
            serial_in(&laptop, json!(["Z-1", "Z-2"]), 0),
        ]));
        let (status, response) = post(&app, "/inventory-adjustments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(net(operation, "inventory"), -1_000, "{}", app.engine);
        assert_eq!(net(operation, "shrinkage"), 1_000);
        assert_eq!(net(operation, "other_income"), 0);
        assert_eq!(entry_len(operation), 2);
        assert_eq!(operation["lines"].as_array().unwrap().len(), 3);
        assert_eq!(operation["lines"][0]["subtotal_base"], 0);
        assert_eq!(stock(&app, &token, &bolt).await, ("4".to_owned(), 0));
        assert_eq!(stock(&app, &token, &laptop).await, ("2".to_owned(), 0));
        assert_eq!(
            serial_costs(&app, &token, &laptop).await,
            vec![("Z-1".to_owned(), 0), ("Z-2".to_owned(), 0)]
        );

        let only_zero = [
            adjustment(json!([in_line(&bolt, "1", 0)])),
            adjustment(json!([out_line(&bolt, "count", "1")])),
            adjustment(json!([serial_in(&laptop, json!(["Z-3"]), 0)])),
            adjustment(json!([serial_out(&laptop, "count", json!(["Z-1"]))])),
        ];
        for body in only_zero {
            let response = post(&app, "/inventory-adjustments", &token, &body).await;
            assert_eq!(
                response.1["message"],
                "the adjustment has no value to post: at least one line needs a value above zero",
                "{}",
                app.engine
            );
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(adjustments_count(&app, &token).await, 1, "{}", app.engine);
        assert_eq!(stock(&app, &token, &bolt).await, ("4".to_owned(), 0));
        assert_eq!(stock(&app, &token, &laptop).await, ("2".to_owned(), 0));
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("Z-1".to_owned(), "in_stock".to_owned()),
                ("Z-2".to_owned(), "in_stock".to_owned()),
            ]
        );
    }
}

#[tokio::test]
async fn adjustment_rejections_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let idle = product(&app, &token, "Idle", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;
        let (status, _) = patch(
            &app,
            &format!("/products/{idle}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200);
        let repair = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "Repair", "kind": "service", "unit": "hr" }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let ghost = "00000000-0000-7000-8000-000000000000";
        let with = |key: &str, value: Value| {
            let mut body = adjustment(json!([out_line(&cable, "count", "1")]));
            body[key] = value;
            body
        };
        let line_with = |key: &str, value: Value| {
            let mut line = out_line(&cable, "count", "1");
            line[key] = value;
            adjustment(json!([line]))
        };
        let many: Vec<Value> = (0..201).map(|_| in_line(&cable, "1", 1)).collect();
        let cases = [
            (adjustment(json!([])), 422),
            (adjustment(json!(many)), 422),
            (adjustment(json!([out_line(&idle, "count", "1")])), 422),
            (adjustment(json!([in_line(&idle, "1", 100)])), 422),
            (adjustment(json!([out_line(&repair, "count", "1")])), 422),
            (adjustment(json!([in_line(&repair, "1", 100)])), 422),
            (adjustment(json!([out_line(ghost, "count", "1")])), 422),
            (adjustment(json!([in_line(ghost, "1", 100)])), 422),
            (adjustment(json!([out_line(&cable, "count", "0")])), 422),
            (
                adjustment(json!([out_line(&cable, "count", "1.0005")])),
                422,
            ),
            (adjustment(json!([out_line(&cable, "count", "-1")])), 422),
            (adjustment(json!([in_line(&cable, "0", 100)])), 422),
            (
                adjustment(json!([{
                    "product_id": cable, "kind": "count", "direction": "in", "quantity": "1",
                }])),
                422,
            ),
            (adjustment(json!([in_line(&cable, "1", -1)])), 422),
            (line_with("value_base", json!(100)), 422),
            (line_with("value_base", json!(0)), 422),
            (line_with("kind", json!("other")), 422),
            (line_with("direction", json!("sideways")), 422),
            (line_with("unit_price", json!(100)), 422),
            (line_with("serials", json!(["SN-1"])), 422),
            (with("contact_id", json!(ghost)), 422),
            (with("currency", json!("USD")), 422),
            (with("date", json!("2027-02-30")), 422),
            (with("memo", json!("x".repeat(501))), 422),
            (
                adjustment(json!([
                    in_line(&cable, "1", i64::MAX),
                    in_line(&cable, "1", i64::MAX)
                ])),
                422,
            ),
        ];
        for (body, status) in cases {
            let response = post(&app, "/inventory-adjustments", &token, &body).await;
            assert_error(&app, response, status, "validation_error");
        }
        assert_eq!(adjustments_count(&app, &token).await, 0, "{}", app.engine);
        assert_eq!(operations(&app, &token).await.len(), 1);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));
        assert_eq!(stock(&app, &token, &idle).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn viewer_cannot_adjust() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let cable = product(&app, &owner, "Cable", false).await;
        buy(&app, &owner, &cable, "5", 500, "2027-01-05").await;
        let viewer = app.viewer_token().await;
        let body = adjustment(json!([out_line(&cable, "shrinkage", "1")]));
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &viewer, &body).await,
            403,
            "forbidden",
        );
        assert_error(
            &app,
            post(&app, "/inventory-adjustments", &viewer, &json!({})).await,
            403,
            "forbidden",
        );
        assert_eq!(adjustments_count(&app, &owner).await, 0, "{}", app.engine);
        assert_eq!(stock(&app, &owner, &cable).await, ("5".to_owned(), 2_500));
        let bookkeeper = app.bookkeeper_token().await;
        let (status, _) = post(&app, "/inventory-adjustments", &bookkeeper, &body).await;
        assert_eq!(status, 201, "{}", app.engine);
    }
}

#[tokio::test]
async fn out_adjustment_before_stock_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-10").await;
        buy_serials(&app, &token, &laptop, 1000, json!(["SN-1"])).await;

        let early = json!({ "date": "2027-01-05", "lines": [out_line(&cable, "shrinkage", "1")] });
        let response = post(&app, "/inventory-adjustments", &token, &early).await;
        assert_eq!(
            response.1["message"], "insufficient stock for Cable on 2027-01-05: 0 available",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock_at_date");

        let early_unit = json!({
            "date": "2027-01-05",
            "lines": [serial_out(&laptop, "shrinkage", json!(["SN-1"]))],
        });
        let response = post(&app, "/inventory-adjustments", &token, &early_unit).await;
        assert_eq!(
            response.1["message"], "serial SN-1 was not in stock on 2027-01-05",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "serial_unavailable_at_date");
        assert_eq!(adjustments_count(&app, &token).await, 0);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));
        assert_eq!(stock(&app, &token, &laptop).await, ("1".to_owned(), 1_000));

        let same_day = json!({
            "date": "2027-01-10",
            "lines": [
                out_line(&cable, "shrinkage", "1"),
                serial_out(&laptop, "count", json!(["SN-1"])),
            ],
        });
        let (status, body) = post(&app, "/inventory-adjustments", &token, &same_day).await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 2_000));
        assert_eq!(stock(&app, &token, &laptop).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn adjustment_serial_unavailable_names_its_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy_serials(&app, &token, &laptop, 1000, json!(["SN-1", "SN-2"])).await;
        let cases = [
            (
                serial_out(&laptop, "count", json!(["SN-9"])),
                409,
                "serial_unavailable",
            ),
            (
                serial_in(&laptop, json!(["SN-2"]), 500),
                409,
                "serial_taken",
            ),
            (out_line(&laptop, "count", "1"), 422, "validation_error"),
        ];
        for (second, status, code) in cases {
            let body = adjustment(json!([
                serial_out(&laptop, "count", json!(["SN-1"])),
                second
            ]));
            let response = post(&app, "/inventory-adjustments", &token, &body).await;
            assert_eq!(response.1["details"]["line"], 1, "{}: {code}", app.engine);
            assert_error(&app, response, status, code);
        }
    }
}
