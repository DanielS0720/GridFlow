mod common;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, created, engines, get, net, operation_id, post, product, stock,
    vat16,
};
use gridflow_store::OperationStatus;
use serde_json::{Value, json};

async fn open_item(app: &TestApp, token: &str, kind: &str, operation: &Value) -> (i64, i64, i64) {
    let (status, body) = get(app, &format!("/open-items?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let item = body["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap()
        .clone();
    (
        item["outstanding"].as_i64().unwrap(),
        item["outstanding_base"].as_i64().unwrap(),
        item["vat_pending_base"].as_i64().unwrap(),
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

async fn snapshot(app: &TestApp, token: &str) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    let (_, products) = get(app, "/products", token).await;
    let (_, receivables) = get(app, "/open-items?kind=receivable", token).await;
    let (_, payables) = get(app, "/open-items?kind=payable", token).await;
    json!({
        "operations": operations,
        "accounts": accounts,
        "products": products,
        "receivables": receivables,
        "payables": payables,
    })
}

async fn revenue_category(app: &TestApp, token: &str) -> String {
    let body = json!({ "name": "Product sales", "level": "revenue" });
    created(app, "/categories", token, "category", &body).await["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn cable(app: &TestApp, token: &str, category: &str) -> String {
    let body = json!({ "name": "Cable", "kind": "resale", "unit": "pza", "revenue_category_id": category });
    created(app, "/products", token, "product", &body).await["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn credit() -> Value {
    json!({ "type": "credit" })
}

fn line(product_id: &str, quantity: &str, unit_price: i64, tax: Value) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit_price": unit_price, "tax": tax })
}

async fn purchase(app: &TestApp, token: &str, date: &str, payment: Value, lines: Value) -> Value {
    let body = json!({ "date": date, "currency": "MXN", "payment": payment, "lines": lines });
    created(app, "/purchases", token, "operation", &body).await
}

async fn sale(app: &TestApp, token: &str, date: &str, payment: Value, lines: Value) -> Value {
    let body = json!({ "date": date, "currency": "MXN", "payment": payment, "lines": lines });
    created(app, "/sales", token, "operation", &body).await
}

fn discounted(source_line_no: i32, subtotal: i64) -> Value {
    json!({ "source_line_no": source_line_no, "subtotal": subtotal })
}

fn discount(date: &str, operation: &Value, lines: Value) -> Value {
    json!({ "date": date, "operation_id": operation["id"], "lines": lines })
}

fn returned(source_line_no: i32, quantity: &str) -> Value {
    json!({ "source_line_no": source_line_no, "quantity": quantity })
}

async fn layers(app: &TestApp, operation: &Value) -> Vec<(i32, String, i64, String, i64)> {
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
            )
        })
        .collect()
}

async fn serial_costs(app: &TestApp, token: &str, product_id: &str) -> Vec<(String, i64, String)> {
    let (status, body) = get(app, &format!("/products/{product_id}/serials"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let mut serials: Vec<(String, i64, String)> = body["serials"]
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
    serials.sort();
    serials
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

#[tokio::test]
async fn sale_discount_reduces_revenue_vat_and_receivable() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "3", 40_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([line(&cable, "2", 100_000, vat16())]),
        )
        .await;

        let body = discount("2027-02-05", &sold, json!([discounted(0, 20_000)]));
        let (status, response) = post(&app, "/sale-discounts", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "sale_discount");
        assert_eq!(operation["related_id"], sold["id"]);
        assert_eq!(operation["date"], "2027-02-05");
        assert_eq!(net(operation, "revenue"), 20_000, "{}", app.engine);
        assert_eq!(net(operation, "vat_output_pending"), 3_200);
        assert_eq!(net(operation, "vat_output_collected"), 0);
        assert_eq!(net(operation, "accounts_receivable"), -23_200);
        assert_eq!(net(operation, "inventory"), 0);
        assert_eq!(net(operation, "cost_of_sales"), 0);
        let revenue_line = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["account"] == "revenue")
            .unwrap()
            .clone();
        assert_eq!(revenue_line["category_id"], category);
        let discount_line = &operation["lines"][0];
        assert_eq!(discount_line["source_operation_id"], sold["id"]);
        assert_eq!(discount_line["source_line_no"], 0);
        assert_eq!(discount_line["quantity"], Value::Null);
        assert_eq!(discount_line["product_id"], cable);
        assert_eq!(discount_line["category_id"], category);
        assert_eq!(discount_line["subtotal"], 20_000);
        assert_eq!(discount_line["tax"], 3_200);
        assert_eq!(discount_line["total"], 23_200);
        assert_eq!(discount_line["subtotal_base"], 20_000);
        assert_eq!(discount_line["tax_base"], 3_200);
        assert_eq!(discount_line["cost_base"], 0);
        let settlement = &operation["settlements"][0];
        assert_eq!(settlement["amount"], 23_200);
        assert_eq!(settlement["carrying_base"], 23_200);
        assert_eq!(settlement["vat_base"], 3_200);
        assert_eq!(operation["movements"], json!([]));
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (208_800, 208_800, 28_800)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 40_000));

        let bank = account(&app, &token, "Bank", "MXN").await;
        let cash = json!({ "type": "cash", "money_account_id": bank });
        let paid = sale(
            &app,
            &token,
            "2027-02-06",
            cash,
            json!([line(&cable, "1", 150_000, vat16())]),
        )
        .await;
        let before = snapshot(&app, &token).await;
        let mut body = discount("2027-02-07", &paid, json!([discounted(0, 15_000)]));
        assert_error(
            &app,
            post(&app, "/sale-discounts", &token, &body).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
        body["refund_account_id"] = json!(bank);
        let operation = created(&app, "/sale-discounts", &token, "operation", &body).await;
        assert_eq!(net(&operation, "revenue"), 15_000);
        assert_eq!(net(&operation, "accounts_receivable"), 0);
        assert_eq!(net(&operation, "vat_output_pending"), 0);
        assert_eq!(net(&operation, "vat_output_collected"), 2_400);
        assert_eq!(net(&operation, "money"), -17_400);
        assert_eq!(operation["settlements"], json!([]));
        assert_eq!(operation["movements"][0]["amount"], -17_400);
        assert_eq!(balance(&app, &token, &bank).await, (156_600, 156_600));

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
        let body = json!({
            "date": "2027-02-08", "currency": "USD", "rate": "17.5", "payment": credit(),
            "lines": [line(&repair, "3", 10_000, vat16())],
        });
        let foreign = created(&app, "/sales", &token, "operation", &body).await;
        let body = discount("2027-02-09", &foreign, json!([discounted(0, 3_000)]));
        let operation = created(&app, "/sale-discounts", &token, "operation", &body).await;
        assert_eq!(operation["currency"], "USD");
        assert_eq!(operation["rate"], "17.500000");
        let discount_line = &operation["lines"][0];
        assert_eq!(discount_line["subtotal"], 3_000);
        assert_eq!(discount_line["tax"], 480);
        assert_eq!(discount_line["total"], 3_480);
        assert_eq!(discount_line["subtotal_base"], 52_500);
        assert_eq!(discount_line["tax_base"], 8_400);
        assert_eq!(net(&operation, "revenue"), 52_500);
        assert_eq!(net(&operation, "vat_output_pending"), 8_400);
        assert_eq!(net(&operation, "accounts_receivable"), -60_900);
        assert_eq!(net(&operation, "fx_gain") + net(&operation, "fx_loss"), 0);
        assert_eq!(
            open_item(&app, &token, "receivable", &foreign).await,
            (31_320, 548_100, 75_600)
        );

        let body =
            json!({ "date": "2027-02-10", "sale_id": foreign["id"], "lines": [returned(0, "3")] });
        let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["subtotal"], 27_000);
        assert_eq!(operation["lines"][0]["tax"], 4_320);
        assert_eq!(net(&operation, "revenue"), 472_500);
        assert_eq!(net(&operation, "vat_output_pending"), 75_600);
        assert_eq!(net(&operation, "accounts_receivable"), -548_100);
        assert_eq!(net(&operation, "fx_gain") + net(&operation, "fx_loss"), 0);
        assert_eq!(
            open_item(&app, &token, "receivable", &foreign).await,
            (0, 0, 0)
        );
    }
}

#[tokio::test]
async fn full_return_after_a_discount_nets_the_line_to_zero() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "3", 10_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([line(&cable, "3", 33_335, vat16())]),
        )
        .await;
        assert_eq!(sold["lines"][0]["subtotal_base"], 100_005);
        assert_eq!(sold["lines"][0]["tax_base"], 16_001);

        let body = discount("2027-02-02", &sold, json!([discounted(0, 10_001)]));
        let given = created(&app, "/sale-discounts", &token, "operation", &body).await;
        assert_eq!(given["lines"][0]["tax"], 1_600, "{}", app.engine);
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (104_405, 104_405, 14_401)
        );

        let mut operations = vec![sold.clone(), given];
        let mut per_return = Vec::new();
        for (date, quantity) in [("2027-02-03", "1"), ("2027-02-04", "2")] {
            let body =
                json!({ "date": date, "sale_id": sold["id"], "lines": [returned(0, quantity)] });
            let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
            let line = &operation["lines"][0];
            per_return.push((
                line["subtotal"].as_i64().unwrap(),
                line["tax"].as_i64().unwrap(),
                line["cost_base"].as_i64().unwrap(),
            ));
            operations.push(operation);
        }
        assert_eq!(
            per_return,
            vec![(30_001, 4_800, 10_000), (60_003, 9_601, 20_000)],
            "{}",
            app.engine
        );
        let total = |account: &str| -> i64 { operations.iter().map(|op| net(op, account)).sum() };
        assert_eq!(total("revenue"), 0);
        assert_eq!(total("vat_output_pending"), 0);
        assert_eq!(total("vat_output_collected"), 0);
        assert_eq!(total("accounts_receivable"), 0);
        assert_eq!(total("fx_gain") + total("fx_loss"), 0);
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (0, 0, 0)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 30_000));

        let before = snapshot(&app, &token).await;
        let body = discount("2027-02-05", &sold, json!([discounted(0, 1)]));
        assert_error(
            &app,
            post(&app, "/sale-discounts", &token, &body).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before);
    }
}

#[tokio::test]
async fn purchase_discount_on_untouched_layer_lowers_cost() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "4", 25_000, vat16())]),
        )
        .await;

        let body = discount("2027-01-15", &bought, json!([discounted(0, 10_000)]));
        let (status, response) = post(&app, "/purchase-discounts", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "purchase_discount");
        assert_eq!(operation["related_id"], bought["id"]);
        assert_eq!(net(operation, "inventory"), -10_000, "{}", app.engine);
        assert_eq!(net(operation, "cost_of_sales"), 0);
        assert_eq!(net(operation, "accounts_payable"), 11_600);
        assert_eq!(net(operation, "vat_input_pending"), -1_600);
        assert_eq!(net(operation, "vat_input_paid"), 0);
        let discount_line = &operation["lines"][0];
        assert_eq!(discount_line["source_operation_id"], bought["id"]);
        assert_eq!(discount_line["quantity"], Value::Null);
        assert_eq!(discount_line["subtotal"], 10_000);
        assert_eq!(discount_line["tax"], 1_600);
        assert_eq!(discount_line["cost_base"], 0);
        assert_eq!(
            layers(&app, &bought).await,
            vec![(0, "4".to_owned(), 90_000, "4".to_owned(), 90_000)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 90_000));
        assert_eq!(
            open_item(&app, &token, "payable", &bought).await,
            (104_400, 104_400, 14_400)
        );

        let body = json!({ "date": "2027-01-16", "purchase_id": bought["id"], "lines": [returned(0, "4")] });
        let operation = created(&app, "/supplier-returns", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["subtotal"], 90_000);
        assert_eq!(operation["lines"][0]["tax"], 14_400);
        assert_eq!(net(&operation, "inventory"), -90_000);
        assert_eq!(net(&operation, "cost_of_sales"), 0);
        assert_eq!(net(&operation, "accounts_payable"), 104_400);
        assert_eq!(net(&operation, "vat_input_pending"), -14_400);
        assert_eq!(open_item(&app, &token, "payable", &bought).await, (0, 0, 0));
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));

        let laptop = product(&app, &token, "Laptop", true).await;
        let body = json!({
            "date": "2027-01-20", "currency": "MXN", "payment": credit(),
            "lines": [{
                "product_id": laptop, "quantity": "2", "unit_price": 1_000_000,
                "tax": "exempt", "serials": ["SN1", "SN2"],
            }],
        });
        let laptops = created(&app, "/purchases", &token, "operation", &body).await;
        let body = discount("2027-01-21", &laptops, json!([discounted(0, 1_000)]));
        let operation = created(&app, "/purchase-discounts", &token, "operation", &body).await;
        assert_eq!(net(&operation, "inventory"), -1_000);
        assert_eq!(net(&operation, "cost_of_sales"), 0);
        assert_eq!(net(&operation, "accounts_payable"), 1_000);
        assert_eq!(
            serial_costs(&app, &token, &laptop).await,
            vec![
                ("SN1".to_owned(), 999_500, "in_stock".to_owned()),
                ("SN2".to_owned(), 999_500, "in_stock".to_owned())
            ]
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("2".to_owned(), 1_999_000)
        );
        let sold = sale(
            &app,
            &token,
            "2027-01-22",
            credit(),
            json!([{ "product_id": laptop, "quantity": "1", "unit_price": 1_500_000, "tax": "exempt", "serials": ["SN1"] }]),
        )
        .await;
        assert_eq!(sold["lines"][0]["cost_base"], 999_500);
    }
}

#[tokio::test]
async fn purchase_discount_after_partial_sale_goes_to_cost_of_sales() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bank = account(&app, &token, "Bank", "MXN").await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "4", 25_000, vat16())]),
        )
        .await;
        sale(
            &app,
            &token,
            "2027-01-12",
            credit(),
            json!([line(&cable, "1", 40_000, json!("exempt"))]),
        )
        .await;

        let body = discount("2027-01-15", &bought, json!([discounted(0, 10_000)]));
        let operation = created(&app, "/purchase-discounts", &token, "operation", &body).await;
        assert_eq!(net(&operation, "cost_of_sales"), -10_000, "{}", app.engine);
        assert_eq!(net(&operation, "inventory"), 0);
        assert_eq!(net(&operation, "accounts_payable"), 11_600);
        assert_eq!(net(&operation, "vat_input_pending"), -1_600);
        assert_eq!(
            layers(&app, &bought).await,
            vec![(0, "4".to_owned(), 100_000, "3".to_owned(), 75_000)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 75_000));

        let laptop = product(&app, &token, "Laptop", true).await;
        let body = json!({
            "date": "2027-01-20", "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{
                "product_id": laptop, "quantity": "2", "unit_price": 1_000_000,
                "tax": vat16(), "serials": ["SN1", "SN2"],
            }],
        });
        let laptops = created(&app, "/purchases", &token, "operation", &body).await;
        assert_eq!(balance(&app, &token, &bank).await, (-2_320_000, -2_320_000));
        sale(
            &app,
            &token,
            "2027-01-21",
            credit(),
            json!([{ "product_id": laptop, "quantity": "1", "unit_price": 1_500_000, "tax": "exempt", "serials": ["SN2"] }]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let mut body = discount("2027-01-22", &laptops, json!([discounted(0, 50_000)]));
        assert_error(
            &app,
            post(&app, "/purchase-discounts", &token, &body).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
        body["refund_account_id"] = json!(bank);
        let operation = created(&app, "/purchase-discounts", &token, "operation", &body).await;
        assert_eq!(net(&operation, "cost_of_sales"), -50_000);
        assert_eq!(net(&operation, "inventory"), 0);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), -8_000);
        assert_eq!(net(&operation, "money"), 58_000);
        assert_eq!(operation["movements"][0]["amount"], 58_000);
        assert_eq!(balance(&app, &token, &bank).await, (-2_262_000, -2_262_000));
        assert_eq!(
            serial_costs(&app, &token, &laptop).await,
            vec![
                ("SN1".to_owned(), 1_000_000, "in_stock".to_owned()),
                ("SN2".to_owned(), 1_000_000, "sold".to_owned())
            ]
        );
    }
}

#[tokio::test]
async fn discount_over_line_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "5", 10_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-20",
            credit(),
            json!([line(&cable, "2", 20_000, vat16())]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let cases = [
            discount("2027-02-05", &sold, json!([discounted(0, 40_001)])),
            discount("2027-02-05", &sold, json!([discounted(0, 0)])),
            discount("2027-02-05", &sold, json!([discounted(0, -1)])),
            discount("2027-02-05", &sold, json!([discounted(1, 100)])),
            discount(
                "2027-02-05",
                &sold,
                json!([discounted(0, 100), discounted(0, 100)]),
            ),
            discount("2027-02-05", &sold, json!([])),
            discount("2027-02-05", &bought, json!([discounted(0, 100)])),
            json!({ "date": "2027-02-05", "operation_id": "00000000-0000-0000-0000-000000000000", "lines": [discounted(0, 100)] }),
            json!({ "date": "2027-02-05", "operation_id": sold["id"], "lines": [{ "source_line_no": 0, "subtotal": 100, "quantity": "1" }] }),
        ];
        for body in &cases {
            assert_error(
                &app,
                post(&app, "/sale-discounts", &token, body).await,
                422,
                "validation_error",
            );
        }
        assert_error(
            &app,
            post(
                &app,
                "/purchase-discounts",
                &token,
                &discount("2027-02-05", &sold, json!([discounted(0, 100)])),
            )
            .await,
            422,
            "validation_error",
        );
        let viewer = app.viewer_token().await;
        let body = discount("2027-02-05", &sold, json!([discounted(0, 100)]));
        assert_error(
            &app,
            post(&app, "/sale-discounts", &viewer, &body).await,
            403,
            "forbidden",
        );
        let body_in = discount("2027-02-05", &bought, json!([discounted(0, 100)]));
        assert_error(
            &app,
            post(&app, "/purchase-discounts", &viewer, &body_in).await,
            403,
            "forbidden",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let body =
            json!({ "date": "2027-02-01", "sale_id": sold["id"], "lines": [returned(0, "1")] });
        created(&app, "/customer-returns", &token, "operation", &body).await;
        let mut tx = app.store().begin().await.unwrap();
        tx.lock_settings().await.unwrap();
        tx.set_closed_through(day("2027-01-31")).await.unwrap();
        tx.commit().await.unwrap();

        let before = snapshot(&app, &token).await;
        for (date, subtotal, status, code) in [
            ("2027-01-31", 100, 409, "period_closed"),
            ("2027-02-05", 20_001, 422, "validation_error"),
        ] {
            let body = discount(date, &sold, json!([discounted(0, subtotal)]));
            assert_error(
                &app,
                post(&app, "/sale-discounts", &token, &body).await,
                status,
                code,
            );
        }
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
        let body = discount("2027-02-05", &sold, json!([discounted(0, 15_000)]));
        let operation = created(&app, "/sale-discounts", &token, "operation", &body).await;
        assert_eq!(operation["date"], "2027-02-05");
        assert_eq!(net(&operation, "revenue"), 15_000);
        let body = discount("2027-02-06", &sold, json!([discounted(0, 5_001)]));
        assert_error(
            &app,
            post(&app, "/sale-discounts", &token, &body).await,
            422,
            "validation_error",
        );
        let body = discount("2027-02-06", &sold, json!([discounted(0, 5_000)]));
        created(&app, "/sale-discounts", &token, "operation", &body).await;
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (0, 0, 0)
        );
        let body = discount("2027-02-07", &sold, json!([discounted(0, 1)]));
        assert_error(
            &app,
            post(&app, "/sale-discounts", &token, &body).await,
            422,
            "validation_error",
        );

        let mut tx = app.store().begin().await.unwrap();
        tx.set_operation_status(operation_id(&bought), OperationStatus::Cancelled)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let before = snapshot(&app, &token).await;
        let body = discount("2027-02-07", &bought, json!([discounted(0, 100)]));
        assert_error(
            &app,
            post(&app, "/purchase-discounts", &token, &body).await,
            409,
            "already_cancelled",
        );
        assert_eq!(snapshot(&app, &token).await, before);
    }
}

#[tokio::test]
async fn discount_before_purchase_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-02-10",
            credit(),
            json!([line(&cable, "5", 10_000, json!("exempt"))]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let early = discount("2027-02-09", &bought, json!([discounted(0, 1_000)]));
        let (status, body) = post(&app, "/purchase-discounts", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "before_source_date", "{}", app.engine);
        assert_eq!(
            body["message"], "date must not be before the date of the purchase",
            "{}",
            app.engine
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = discount("2027-02-10", &bought, json!([discounted(0, 1_000)]));
        let operation = created(&app, "/purchase-discounts", &token, "operation", &same_day).await;
        assert_eq!(operation["date"], "2027-02-10");
        assert_eq!(
            open_item(&app, &token, "payable", &bought).await,
            (49_000, 49_000, 0)
        );
    }
}

#[tokio::test]
async fn sale_discount_before_sale_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "5", 10_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-02-10",
            credit(),
            json!([line(&cable, "2", 20_000, vat16())]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let early = discount("2027-02-09", &sold, json!([discounted(0, 1_000)]));
        let (status, body) = post(&app, "/sale-discounts", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "before_source_date", "{}", app.engine);
        assert_eq!(
            body["message"], "date must not be before the date of the sale",
            "{}",
            app.engine
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = discount("2027-02-10", &sold, json!([discounted(0, 1_000)]));
        let operation = created(&app, "/sale-discounts", &token, "operation", &same_day).await;
        assert_eq!(operation["date"], "2027-02-10");
    }
}
