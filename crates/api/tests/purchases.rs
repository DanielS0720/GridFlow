mod common;

use common::{
    TestApp, account, assert_error, created, engines, get, net, operations, post, product,
    serial_statuses, stock, vat16,
};
use serde_json::{Value, json};

async fn payables(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/open-items?kind=payable", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn credit_purchase_in_mxn_posts_inventory_vat_and_payable() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "credit", "due_date": "2027-02-10" },
            "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 50000, "tax": vat16() }],
        });
        let (status, response) = post(&app, "/purchases", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "purchase");
        assert_eq!(response["warnings"], json!([]));
        assert_eq!(net(operation, "inventory"), 100_000, "{}", app.engine);
        assert_eq!(net(operation, "vat_input_pending"), 16_000);
        assert_eq!(net(operation, "accounts_payable"), -116_000);
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(operation["lines"][0]["total"], 116_000);
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 100_000));
        let items = payables(&app, &token).await;
        assert_eq!(items.len(), 1, "{}", app.engine);
        assert_eq!(items[0]["outstanding"], 116_000);
        assert_eq!(items[0]["outstanding_base"], 116_000);
        assert_eq!(items[0]["vat_pending_base"], 16_000);
        assert_eq!(items[0]["due_date"], "2027-02-10");
        let id = operation["id"].as_str().unwrap();
        let (status, detail) = get(&app, &format!("/operations/{id}"), &token).await;
        assert_eq!(status, 200, "{}: {detail}", app.engine);
        assert_eq!(&detail["operation"], operation);
        let listed = operations(&app, &token).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["id"], id);
    }
}

#[tokio::test]
async fn usd_cash_purchase_from_mxn_account() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "17.500000",
            "payment": { "type": "cash", "money_account_id": bank, "amount": 205000 },
            "lines": [{ "product_id": cable, "quantity": "10", "unit_price": 1000, "tax": vat16() }],
        });
        let (status, response) = post(&app, "/purchases", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["rate"], "17.500000");
        assert_eq!(net(operation, "inventory"), 175_000, "{}", app.engine);
        assert_eq!(net(operation, "vat_input_pending"), 0);
        assert_eq!(net(operation, "vat_input_paid"), 28_000);
        assert_eq!(net(operation, "money"), -205_000);
        assert_eq!(net(operation, "accounts_payable"), 0);
        assert_eq!(net(operation, "fx_loss"), 2_000);
        assert_eq!(net(operation, "fx_gain"), 0);
        assert_eq!(operation["movements"][0]["amount"], -205_000);
        assert_eq!(operation["settlements"][0]["paid_base"], 205_000);
        assert_eq!(
            stock(&app, &token, &cable).await,
            ("10".to_owned(), 175_000)
        );
        let items = payables(&app, &token).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["original"], 11_600);
        assert_eq!(items[0]["outstanding"], 0);
        assert_eq!(items[0]["outstanding_base"], 0);
        assert_eq!(items[0]["vat_pending_base"], 0);
        let (_, open) = get(&app, "/open-items?kind=payable&open=true", &token).await;
        assert_eq!(open["open_items"], json!([]));
    }
}

#[tokio::test]
async fn mxn_cash_purchase_from_mxn_account_has_no_fx() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": cash },
            "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 50000, "tax": vat16() }],
        });
        let operation = created(&app, "/purchases", &token, "operation", &body).await;
        assert_eq!(net(&operation, "money"), -116_000, "{}", app.engine);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), 16_000);
        let lines = operation["entry"]["lines"].as_array().unwrap();
        assert!(
            lines
                .iter()
                .all(|l| l["account"] != "fx_gain" && l["account"] != "fx_loss")
        );
        assert_eq!(operation["movements"][0]["amount"], -116_000);
        assert_eq!(operation["movements"][0]["amount_base"], -116_000);
        let items = payables(&app, &token).await;
        assert_eq!(
            (
                items[0]["outstanding"].as_i64(),
                items[0]["outstanding_base"].as_i64()
            ),
            (Some(0), Some(0))
        );
    }
}

#[tokio::test]
async fn usd_cash_purchase_from_usd_account() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "17.5",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{ "product_id": cable, "quantity": "10", "unit_price": 1000, "tax": vat16() }],
        });
        let operation = created(&app, "/purchases", &token, "operation", &body).await;
        let lines = operation["entry"]["lines"].as_array().unwrap();
        let debit: i64 = lines.iter().map(|l| l["debit"].as_i64().unwrap()).sum();
        let credit: i64 = lines.iter().map(|l| l["credit"].as_i64().unwrap()).sum();
        assert_eq!(debit, credit, "{}", app.engine);
        assert_eq!(net(&operation, "inventory"), 175_000);
        assert_eq!(net(&operation, "money"), -203_000);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), 28_000);
        assert!(
            lines
                .iter()
                .all(|l| l["account"] != "fx_gain" && l["account"] != "fx_loss")
        );
        assert_eq!(operation["movements"][0]["amount"], -11_600);
        assert_eq!(operation["movements"][0]["amount_base"], -203_000);
        let items = payables(&app, &token).await;
        assert_eq!(
            (
                items[0]["outstanding"].as_i64(),
                items[0]["outstanding_base"].as_i64()
            ),
            (Some(0), Some(0))
        );
    }
}

#[tokio::test]
async fn serial_purchase_creates_items_with_split_cost() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "16.666667",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": laptop, "quantity": "3", "unit_price": 2, "tax": "exempt",
                "serials": [" SN-1 ", "SN-2", "SN-3"],
            }],
        });
        let operation = created(&app, "/purchases", &token, "operation", &body).await;
        assert_eq!(
            operation["lines"][0]["subtotal_base"], 100,
            "{}",
            app.engine
        );
        assert_eq!(net(&operation, "inventory"), 100);
        let (_, serials) = get(&app, &format!("/products/{laptop}/serials"), &token).await;
        let costs: Vec<(&str, i64)> = serials["serials"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["serial"].as_str().unwrap(), s["cost"].as_i64().unwrap()))
            .collect();
        assert_eq!(
            costs,
            vec![("SN-1", 33), ("SN-2", 34), ("SN-3", 33)],
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("3".to_owned(), 100));
    }
}

fn purchase(lines: Value) -> Value {
    json!({
        "date": "2027-01-10",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": lines,
    })
}

fn serial_line(product_id: &str, quantity: &str, serials: Value) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit_price": 1000, "tax": vat16(), "serials": serials })
}

#[tokio::test]
async fn serial_rules() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let cable = product(&app, &token, "Cable", false).await;
        let body = purchase(json!([serial_line(&laptop, "1", json!(["A"]))]));
        let (status, _) = post(&app, "/purchases", &token, &body).await;
        assert_eq!(status, 201, "{}", app.engine);
        let cable_line =
            json!({ "product_id": cable, "quantity": "1", "unit_price": 10, "tax": vat16() });
        let rejected = [
            (
                json!([serial_line(&laptop, "2", json!(["B"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&laptop, "1", json!([]))]),
                422,
                "validation_error",
            ),
            (
                json!([{ "product_id": laptop, "quantity": "1", "unit_price": 10, "tax": vat16() }]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&laptop, "2", json!(["B", " B "]))]),
                422,
                "validation_error",
            ),
            (
                json!([
                    serial_line(&laptop, "1", json!(["C"])),
                    serial_line(&laptop, "1", json!(["C"]))
                ]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&laptop, "1", json!(["  "]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&laptop, "1", json!(["x".repeat(65)]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&laptop, "1.5", json!(["D"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_line(&cable, "1", json!(["E"]))]),
                422,
                "validation_error",
            ),
            (
                json!([cable_line.clone(), serial_line(&laptop, "1", json!(["A"]))]),
                409,
                "serial_taken",
            ),
            (
                json!([cable_line, serial_line(&laptop, "2", json!(["F", " A"]))]),
                409,
                "serial_taken",
            ),
        ];
        for (lines, status, code) in rejected {
            let response = post(&app, "/purchases", &token, &purchase(lines)).await;
            assert_error(&app, response, status, code);
        }
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        assert_eq!(payables(&app, &token).await.len(), 1);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
        let (_, serials) = get(&app, &format!("/products/{laptop}/serials"), &token).await;
        assert_eq!(serials["serials"].as_array().unwrap().len(), 1);
    }
}

async fn buy(app: &TestApp, token: &str, product_id: &str, date: &str, serial: &str) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": "1", "unit_price": 1000, "tax": "exempt", "serials": [serial] }],
    });
    created(app, "/purchases", token, "operation", &body).await
}

async fn give_back(app: &TestApp, token: &str, bought: &Value, serial: &str) -> Value {
    let body = json!({
        "date": "2027-01-20",
        "purchase_id": bought["id"],
        "lines": [{ "source_line_no": 0, "quantity": "1", "serials": [serial] }],
    });
    created(app, "/supplier-returns", token, "operation", &body).await
}

async fn sell(app: &TestApp, token: &str, product_id: &str, serial: &str) -> (u16, Value) {
    let body = json!({
        "date": "2027-02-10",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": "1", "unit_price": 5000, "tax": "exempt", "serials": [serial] }],
    });
    post(app, "/sales", token, &body).await
}

async fn statuses(app: &TestApp, token: &str, product_id: &str) -> Vec<(String, String)> {
    let mut found = serial_statuses(app, token, product_id).await;
    found.sort();
    found
}

fn unit(serial: &str, status: &str) -> (String, String) {
    (serial.to_owned(), status.to_owned())
}

#[tokio::test]
async fn serial_reused_after_supplier_return() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let first = buy(&app, &token, &laptop, "2027-01-10", "SN1").await;
        give_back(&app, &token, &first, "SN1").await;
        assert_eq!(stock(&app, &token, &laptop).await, ("0".to_owned(), 0));

        buy(&app, &token, &laptop, "2027-01-25", "SN1").await;
        assert_eq!(
            statuses(&app, &token, &laptop).await,
            vec![unit("SN1", "in_stock"), unit("SN1", "returned")],
            "{}",
            app.engine
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("1".to_owned(), 1000),
            "{}",
            app.engine
        );

        let again = json!({
            "date": "2027-01-26",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [serial_line(&laptop, "1", json!(["SN1"]))],
        });
        assert_error(
            &app,
            post(&app, "/purchases", &token, &again).await,
            409,
            "serial_taken",
        );
    }
}

#[tokio::test]
async fn serial_reused_after_write_off() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy(&app, &token, &laptop, "2027-01-10", "SN1").await;
        let written_off = json!({
            "date": "2027-01-20",
            "lines": [{ "product_id": laptop, "kind": "shrinkage", "direction": "out", "quantity": "1", "serials": ["SN1"] }],
        });
        created(
            &app,
            "/inventory-adjustments",
            &token,
            "operation",
            &written_off,
        )
        .await;
        assert_eq!(
            statuses(&app, &token, &laptop).await,
            vec![unit("SN1", "written_off")]
        );

        buy(&app, &token, &laptop, "2027-01-25", "SN1").await;
        assert_eq!(
            statuses(&app, &token, &laptop).await,
            vec![unit("SN1", "in_stock"), unit("SN1", "written_off")],
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("1".to_owned(), 1000));
    }
}

#[tokio::test]
async fn sold_serial_still_blocks() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy(&app, &token, &laptop, "2027-01-10", "SN1").await;
        let (status, sold) = sell(&app, &token, &laptop, "SN1").await;
        assert_eq!(status, 201, "{}: {sold}", app.engine);

        let again = json!({
            "date": "2027-02-11",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [serial_line(&laptop, "1", json!(["SN1"]))],
        });
        assert_error(
            &app,
            post(&app, "/purchases", &token, &again).await,
            409,
            "serial_taken",
        );
        assert_eq!(
            statuses(&app, &token, &laptop).await,
            vec![unit("SN1", "sold")]
        );
        assert_eq!(operations(&app, &token).await.len(), 2);
    }
}

#[tokio::test]
async fn sale_picks_the_live_item() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let first = buy(&app, &token, &laptop, "2027-01-10", "SN1").await;
        give_back(&app, &token, &first, "SN1").await;
        let body = json!({
            "date": "2027-01-25",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": laptop, "quantity": "1", "unit_price": 2000, "tax": "exempt", "serials": ["SN1"] }],
        });
        created(&app, "/purchases", &token, "operation", &body).await;

        let (status, sold) = sell(&app, &token, &laptop, "SN1").await;
        assert_eq!(status, 201, "{}: {sold}", app.engine);
        assert_eq!(
            net(&sold["operation"], "cost_of_sales"),
            2000,
            "{}",
            app.engine
        );
        assert_eq!(
            statuses(&app, &token, &laptop).await,
            vec![unit("SN1", "returned"), unit("SN1", "sold")],
            "{}",
            app.engine
        );

        let second = buy(&app, &token, &laptop, "2027-01-13", "SN3").await;
        give_back(&app, &token, &second, "SN3").await;
        assert_error(
            &app,
            sell(&app, &token, &laptop, "SN3").await,
            409,
            "serial_unavailable",
        );
        assert_error(
            &app,
            sell(&app, &token, &laptop, "SN1").await,
            409,
            "serial_unavailable",
        );
    }
}

#[tokio::test]
async fn foreign_currency_needs_a_rate_and_base_currency_rejects_one() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let line =
            json!([{ "product_id": cable, "quantity": "1", "unit_price": 100, "tax": vat16() }]);
        let cases = [
            json!({ "currency": "USD" }),
            json!({ "currency": "USD", "rate": "abc" }),
            json!({ "currency": "USD", "rate": "0" }),
            json!({ "currency": "USD", "rate": "17.1234567" }),
            json!({ "currency": "MXN", "rate": "1" }),
            json!({ "currency": "MXN", "rate": "17.5" }),
        ];
        for case in cases {
            let mut body = purchase(line.clone());
            for (key, value) in case.as_object().unwrap() {
                body[key] = value.clone();
            }
            let response = post(&app, "/purchases", &token, &body).await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(operations(&app, &token).await.len(), 0, "{}", app.engine);
    }
}

#[tokio::test]
async fn viewer_cannot_purchase() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let cable = product(&app, &owner, "Cable", false).await;
        let viewer = app.viewer_token().await;
        let body = purchase(
            json!([{ "product_id": cable, "quantity": "1", "unit_price": 100, "tax": vat16() }]),
        );
        assert_error(
            &app,
            post(&app, "/purchases", &viewer, &body).await,
            403,
            "forbidden",
        );
        assert_error(
            &app,
            post(&app, "/purchases", &viewer, &json!({})).await,
            403,
            "forbidden",
        );
        assert_eq!(operations(&app, &viewer).await.len(), 0, "{}", app.engine);
        assert_eq!(payables(&app, &viewer).await.len(), 0);
        let (status, _) = post(&app, "/purchases", &owner, &body).await;
        assert_eq!(status, 201);
        let listed = operations(&app, &viewer).await;
        assert_eq!(listed.len(), 1);
        let id = listed[0]["id"].as_str().unwrap();
        let (status, _) = get(&app, &format!("/operations/{id}"), &viewer).await;
        assert_eq!(status, 200);
        assert_eq!(payables(&app, &viewer).await.len(), 1);
    }
}

#[tokio::test]
async fn serial_threshold_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let press = product(&app, &token, "Press", false).await;
        let cheap = product(&app, &token, "Cheap", false).await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let body = purchase(json!([
            { "product_id": press, "quantity": "1", "unit_price": 6_000_000, "tax": vat16() },
            { "product_id": press, "quantity": "2", "unit_price": 6_000_000, "tax": vat16() },
            { "product_id": cheap, "quantity": "2", "unit_price": 5_000_000, "tax": vat16() },
            serial_line(&laptop, "1", json!(["L1"])),
        ]));
        let mut laptop_line = body["lines"][3].clone();
        laptop_line["unit_price"] = json!(9_000_000);
        let mut body = body;
        body["lines"][3] = laptop_line;
        let (status, response) = post(&app, "/purchases", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "serial_suggested",
                "message": "product Press costs more than the serial-number threshold; tracking it by serial number is suggested",
                "product_id": press,
            }]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn operation_and_open_item_reads_validate_their_input() {
    for app in engines().await {
        let token = app.owner_token().await;
        let ghost = "00000000-0000-7000-8000-000000000000";
        assert_error(
            &app,
            get(&app, &format!("/operations/{ghost}"), &token).await,
            404,
            "not_found",
        );
        assert_error(
            &app,
            get(&app, "/operations/nope", &token).await,
            422,
            "validation_error",
        );
        assert_error(
            &app,
            get(&app, "/operations?kind=nope", &token).await,
            422,
            "validation_error",
        );
        assert_error(
            &app,
            get(&app, "/open-items", &token).await,
            422,
            "validation_error",
        );
        let (status, body) = get(
            &app,
            "/operations?kind=purchase&status=active&from=2027-01-01&to=2027-12-31",
            &token,
        )
        .await;
        assert_eq!(
            (status, body),
            (200, json!({ "operations": [], "next_cursor": null }))
        );
    }
}

#[tokio::test]
async fn serial_suggested_warning_keeps_product_id() {
    for app in engines().await {
        let token = app.owner_token().await;
        let press = product(&app, &token, "Press", false).await;
        let body = purchase(json!([
            { "product_id": press, "quantity": "1", "unit_price": 6_000_000, "tax": vat16() },
        ]));
        let (status, response) = post(&app, "/purchases", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "serial_suggested",
                "message": "product Press costs more than the serial-number threshold; tracking it by serial number is suggested",
                "product_id": press,
            }]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn purchase_serial_taken_names_its_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        buy(&app, &token, &laptop, "2027-01-05", "SN1").await;
        let body = purchase(json!([
            serial_line(&laptop, "1", json!(["SN2"])),
            serial_line(&laptop, "1", json!(["SN1"])),
        ]));
        let response = post(&app, "/purchases", &token, &body).await;
        assert_eq!(response.1["details"]["line"], 1, "{}", app.engine);
        assert_error(&app, response, 409, "serial_taken");
    }
}

#[tokio::test]
async fn a_repeated_serial_names_the_line_that_repeats_it() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        for (path, body) in [
            (
                "/purchases",
                purchase(json!([
                    serial_line(&laptop, "1", json!(["SN1"])),
                    serial_line(&laptop, "1", json!([" SN1 "])),
                ])),
            ),
            (
                "/inventory-adjustments",
                json!({
                    "date": "2027-01-10",
                    "lines": [
                        { "product_id": laptop, "kind": "count", "direction": "in", "quantity": "1", "value_base": 500, "serials": ["SN1"] },
                        { "product_id": laptop, "kind": "count", "direction": "in", "quantity": "1", "value_base": 500, "serials": ["SN1"] },
                    ],
                }),
            ),
        ] {
            let response = post(&app, path, &token, &body).await;
            assert_eq!(
                response.1["message"], "a serial number is repeated",
                "{}: {path}",
                app.engine
            );
            assert_eq!(response.1["details"]["line"], 1, "{}: {path}", app.engine);
            assert_error(&app, response, 422, "validation_error");
        }
    }
}
