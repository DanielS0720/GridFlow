mod common;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, consumptions, created, engines, get, net, operation_id, post,
    product, serial_movements, serial_statuses, stock, vat16,
};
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

fn returned(source_line_no: i32, quantity: &str) -> Value {
    json!({ "source_line_no": source_line_no, "quantity": quantity })
}

fn customer_return(date: &str, sale: &Value, lines: Value) -> Value {
    json!({ "date": date, "sale_id": sale["id"], "lines": lines })
}

fn supplier_return(date: &str, purchase: &Value, lines: Value) -> Value {
    json!({ "date": date, "purchase_id": purchase["id"], "lines": lines })
}

async fn layers(
    app: &TestApp,
    operation: &Value,
) -> Vec<(i32, NaiveDate, String, i64, String, i64)> {
    let mut tx = app.store().begin().await.unwrap();
    tx.layers_for_operation(operation_id(operation))
        .await
        .unwrap()
        .into_iter()
        .map(|layer| {
            (
                layer.line_no,
                layer.date,
                layer.qty_in.to_string(),
                layer.cost_in,
                layer.qty_remaining.to_string(),
                layer.cost_remaining,
            )
        })
        .collect()
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

#[tokio::test]
async fn partial_return_of_credit_sale_reduces_receivable_and_restocks_at_original_cost() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "2", 40_000, json!("exempt"))]),
        )
        .await;
        purchase(
            &app,
            &token,
            "2027-01-11",
            credit(),
            json!([line(&cable, "2", 60_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([line(&cable, "3", 150_000, vat16())]),
        )
        .await;
        assert_eq!(sold["lines"][0]["cost_base"], 140_000);

        let (status, response) = post(
            &app,
            "/customer-returns",
            &token,
            &customer_return("2027-02-05", &sold, json!([returned(0, "1")])),
        )
        .await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "customer_return");
        assert_eq!(operation["related_id"], sold["id"]);
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(net(operation, "revenue"), 150_000, "{}", app.engine);
        assert_eq!(net(operation, "inventory"), 46_667);
        assert_eq!(net(operation, "cost_of_sales"), -46_667);
        assert_eq!(net(operation, "accounts_receivable"), -174_000);
        assert_eq!(net(operation, "vat_output_pending"), 24_000);
        assert_eq!(net(operation, "vat_output_collected"), 0);
        let revenue_line = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["account"] == "revenue")
            .unwrap()
            .clone();
        assert_eq!(revenue_line["category_id"], category);
        let returned_line = &operation["lines"][0];
        assert_eq!(returned_line["source_operation_id"], sold["id"]);
        assert_eq!(returned_line["source_line_no"], 0);
        assert_eq!(returned_line["quantity"], "1");
        assert_eq!(returned_line["category_id"], category);
        assert_eq!(returned_line["subtotal"], 150_000);
        assert_eq!(returned_line["tax"], 24_000);
        assert_eq!(returned_line["total"], 174_000);
        assert_eq!(returned_line["subtotal_base"], 150_000);
        assert_eq!(returned_line["tax_base"], 24_000);
        assert_eq!(returned_line["cost_base"], 46_667);
        let settlement = &operation["settlements"][0];
        assert_eq!(settlement["amount"], 174_000);
        assert_eq!(settlement["carrying_base"], 174_000);
        assert_eq!(settlement["paid_base"], 174_000);
        assert_eq!(settlement["vat_base"], 24_000);
        assert_eq!(operation["movements"], json!([]));
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (348_000, 348_000, 48_000)
        );
        assert_eq!(
            layers(&app, operation).await,
            vec![(
                0,
                day("2027-02-05"),
                "1".to_owned(),
                46_667,
                "1".to_owned(),
                46_667
            )]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 106_667));
    }
}

#[tokio::test]
async fn return_of_paid_sale_refunds_from_account() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bank = account(&app, &token, "Bank", "MXN").await;
        let dollars = account(&app, &token, "Dollars", "USD").await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "1", 50_000, json!("exempt"))]),
        )
        .await;
        let cash = json!({ "type": "cash", "money_account_id": bank });
        let sold = sale(
            &app,
            &token,
            "2027-02-01",
            cash,
            json!([line(&cable, "1", 150_000, vat16())]),
        )
        .await;
        assert_eq!(balance(&app, &token, &bank).await, (174_000, 174_000));

        let before = snapshot(&app, &token).await;
        let body = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &body).await,
            422,
            "validation_error",
        );
        let mut wrong = body.clone();
        wrong["refund_account_id"] = json!(dollars);
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &wrong).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let mut body = body;
        body["refund_account_id"] = json!(bank);
        let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
        assert_eq!(net(&operation, "revenue"), 150_000, "{}", app.engine);
        assert_eq!(net(&operation, "inventory"), 50_000);
        assert_eq!(net(&operation, "cost_of_sales"), -50_000);
        assert_eq!(net(&operation, "accounts_receivable"), 0);
        assert_eq!(net(&operation, "vat_output_pending"), 0);
        assert_eq!(net(&operation, "vat_output_collected"), 24_000);
        assert_eq!(net(&operation, "money"), -174_000);
        let money_line = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["account"] == "money")
            .unwrap()
            .clone();
        assert_eq!(money_line["money_account_id"], bank);
        assert_eq!(operation["settlements"], json!([]));
        assert_eq!(operation["movements"][0]["money_account_id"], bank);
        assert_eq!(operation["movements"][0]["amount"], -174_000);
        assert_eq!(operation["movements"][0]["amount_base"], -174_000);
        assert_eq!(balance(&app, &token, &bank).await, (0, 0));
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (0, 0, 0)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 50_000));
    }
}

#[tokio::test]
async fn returns_add_up_to_the_sale_exactly() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "1", 10_000, json!("exempt"))]),
        )
        .await;
        purchase(
            &app,
            &token,
            "2027-01-11",
            credit(),
            json!([line(&cable, "2", 10_001, json!("exempt"))]),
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
        let sold_line = &sold["lines"][0];
        assert_eq!(sold_line["subtotal_base"], 100_005);
        assert_eq!(sold_line["tax_base"], 16_001);
        assert_eq!(sold_line["cost_base"], 30_002);

        let mut revenue = 0;
        let mut vat = 0;
        let mut cost = 0;
        let mut receivable = 0;
        let mut per_return = Vec::new();
        for date in ["2027-02-02", "2027-02-03", "2027-02-04"] {
            let body = customer_return(date, &sold, json!([returned(0, "1")]));
            let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
            let line = &operation["lines"][0];
            per_return.push((
                line["subtotal_base"].as_i64().unwrap(),
                line["tax_base"].as_i64().unwrap(),
                line["cost_base"].as_i64().unwrap(),
            ));
            revenue += net(&operation, "revenue");
            vat += net(&operation, "vat_output_pending") + net(&operation, "vat_output_collected");
            cost += net(&operation, "inventory");
            receivable += net(&operation, "accounts_receivable");
        }
        assert_eq!(
            per_return,
            vec![
                (33_335, 5_334, 10_001),
                (33_335, 5_334, 10_001),
                (33_335, 5_333, 10_000)
            ],
            "{}",
            app.engine
        );
        assert_eq!(revenue, 100_005);
        assert_eq!(vat, 16_001);
        assert_eq!(cost, 30_002);
        assert_eq!(receivable, -116_006);
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (0, 0, 0)
        );
        assert_eq!(stock(&app, &token, &cable).await, ("3".to_owned(), 30_002));

        let before = snapshot(&app, &token).await;
        let body = customer_return("2027-02-05", &sold, json!([returned(0, "0.001")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &body).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before);
    }
}

#[tokio::test]
async fn serial_return_brings_back_the_same_piece() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let serial_line = |quantity: &str, unit_price: i64, serials: Value| {
            json!({
                "product_id": laptop, "quantity": quantity, "unit_price": unit_price,
                "tax": vat16(), "serials": serials,
            })
        };
        purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([serial_line("1", 1_000_000, json!(["SN1"]))]),
        )
        .await;
        purchase(
            &app,
            &token,
            "2027-01-11",
            credit(),
            json!([serial_line("1", 1_200_000, json!(["SN2"]))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([serial_line("2", 1_500_000, json!(["SN1", "SN2"]))]),
        )
        .await;
        assert_eq!(sold["lines"][0]["cost_base"], 2_200_000);

        let body = customer_return(
            "2027-02-05",
            &sold,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": [" SN2 "] }]),
        );
        let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
        assert_eq!(net(&operation, "revenue"), 1_500_000, "{}", app.engine);
        assert_eq!(net(&operation, "inventory"), 1_200_000);
        assert_eq!(net(&operation, "cost_of_sales"), -1_200_000);
        assert_eq!(operation["lines"][0]["cost_base"], 1_200_000);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "in".to_owned(), 1_200_000)]
        );
        let mut statuses = serial_statuses(&app, &token, &laptop).await;
        statuses.sort();
        assert_eq!(
            statuses,
            vec![
                ("SN1".to_owned(), "sold".to_owned()),
                ("SN2".to_owned(), "in_stock".to_owned())
            ]
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("1".to_owned(), 1_200_000)
        );
        assert_eq!(layers(&app, &operation).await, Vec::new());

        let before = snapshot(&app, &token).await;
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &body).await,
            409,
            "serial_unavailable",
        );
        let unknown = customer_return(
            "2027-02-05",
            &sold,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN9"] }]),
        );
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &unknown).await,
            422,
            "validation_error",
        );
        let missing = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &missing).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        sale(
            &app,
            &token,
            "2027-02-06",
            credit(),
            json!([serial_line("1", 1_600_000, json!(["SN2"]))]),
        )
        .await;
        let before = snapshot(&app, &token).await;
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &body).await,
            409,
            "serial_unavailable",
        );
        assert_eq!(snapshot(&app, &token).await, before);
    }
}

#[tokio::test]
async fn over_return_rejected() {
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
            "2027-02-01",
            credit(),
            json!([line(&cable, "2", 20_000, vat16())]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let cases = [
            customer_return("2027-02-05", &sold, json!([returned(0, "3")])),
            customer_return("2027-02-05", &sold, json!([returned(0, "0")])),
            customer_return("2027-02-05", &sold, json!([returned(1, "1")])),
            customer_return(
                "2027-02-05",
                &sold,
                json!([returned(0, "1"), returned(0, "1")]),
            ),
            customer_return("2027-02-05", &sold, json!([])),
            customer_return("2027-02-05", &bought, json!([returned(0, "1")])),
            json!({ "date": "2027-02-05", "sale_id": "00000000-0000-0000-0000-000000000000", "lines": [returned(0, "1")] }),
            json!({ "date": "2027-02-05", "sale_id": sold["id"], "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["X"] }] }),
        ];
        for body in &cases {
            assert_error(
                &app,
                post(&app, "/customer-returns", &token, body).await,
                422,
                "validation_error",
            );
        }
        let viewer = app.viewer_token().await;
        let body = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &viewer, &body).await,
            403,
            "forbidden",
        );
        let body_out = supplier_return("2027-02-05", &bought, json!([returned(0, "1")]));
        assert_error(
            &app,
            post(&app, "/supplier-returns", &viewer, &body_out).await,
            403,
            "forbidden",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        created(&app, "/customer-returns", &token, "operation", &body).await;
        let before = snapshot(&app, &token).await;
        let rest = customer_return("2027-02-05", &sold, json!([returned(0, "1.001")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &rest).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before);
        let rest = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        created(&app, "/customer-returns", &token, "operation", &rest).await;
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &rest).await,
            422,
            "validation_error",
        );
    }
}

#[tokio::test]
async fn return_against_a_closed_period_is_dated_in_the_open_one() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        purchase(
            &app,
            &token,
            "2027-01-05",
            credit(),
            json!([line(&cable, "2", 10_000, json!("exempt"))]),
        )
        .await;
        let sold = sale(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "2", 20_000, json!("exempt"))]),
        )
        .await;
        let mut tx = app.store().begin().await.unwrap();
        tx.lock_settings().await.unwrap();
        tx.set_closed_through(day("2027-01-31")).await.unwrap();
        tx.commit().await.unwrap();

        let before = snapshot(&app, &token).await;
        let late = customer_return("2027-01-31", &sold, json!([returned(0, "1")]));
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &late).await,
            409,
            "period_closed",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let body = customer_return("2027-02-03", &sold, json!([returned(0, "1")]));
        let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
        assert_eq!(operation["date"], "2027-02-03");
        assert_eq!(operation["entry"]["date"], "2027-02-03");
        assert_eq!(net(&operation, "revenue"), 20_000);
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (20_000, 20_000, 0)
        );
    }
}

#[tokio::test]
async fn foreign_sale_returns_at_the_sale_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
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
        let pesos = account(&app, &token, "Pesos", "MXN").await;
        let body = json!({
            "date": "2027-02-01", "currency": "USD", "rate": "17.5", "payment": credit(),
            "lines": [line(&repair, "3", 10_000, vat16())],
        });
        let sold = created(&app, "/sales", &token, "operation", &body).await;

        let before = snapshot(&app, &token).await;
        let mut wrong = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        wrong["refund_account_id"] = json!(pesos);
        assert_error(
            &app,
            post(&app, "/customer-returns", &token, &wrong).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let body = customer_return("2027-02-05", &sold, json!([returned(0, "1")]));
        let operation = created(&app, "/customer-returns", &token, "operation", &body).await;
        assert_eq!(operation["currency"], "USD");
        assert_eq!(operation["rate"], "17.500000");
        assert_eq!(operation["lines"][0]["total"], 11_600);
        assert_eq!(net(&operation, "revenue"), 175_000, "{}", app.engine);
        assert_eq!(net(&operation, "vat_output_pending"), 28_000);
        assert_eq!(net(&operation, "accounts_receivable"), -203_000);
        assert_eq!(net(&operation, "inventory"), 0);
        assert_eq!(net(&operation, "fx_gain") + net(&operation, "fx_loss"), 0);
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (23_200, 406_000, 56_000)
        );
    }
}

#[tokio::test]
async fn supplier_return_from_consumed_layer() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "2", 50_000, json!("exempt"))]),
        )
        .await;
        sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([line(&cable, "1", 90_000, json!("exempt"))]),
        )
        .await;

        let body = supplier_return("2027-02-05", &bought, json!([returned(0, "1")]));
        created(&app, "/supplier-returns", &token, "operation", &body).await;

        let before = snapshot(&app, &token).await;
        let more = supplier_return("2027-02-06", &bought, json!([returned(0, "0.5")]));
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &more).await,
            409,
            "layer_consumed",
        );
        let sold_out = supplier_return("2027-02-06", &bought, json!([returned(0, "2")]));
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &sold_out).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn supplier_return_reduces_payable_and_vat() {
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
            json!([line(&cable, "3", 50_000, vat16())]),
        )
        .await;

        let body = supplier_return("2027-02-05", &bought, json!([returned(0, "1")]));
        let (status, response) = post(&app, "/supplier-returns", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "supplier_return");
        assert_eq!(operation["related_id"], bought["id"]);
        assert_eq!(net(operation, "inventory"), -50_000, "{}", app.engine);
        assert_eq!(net(operation, "cost_of_sales"), 0);
        assert_eq!(net(operation, "accounts_payable"), 58_000);
        assert_eq!(net(operation, "vat_input_pending"), -8_000);
        assert_eq!(net(operation, "vat_input_paid"), 0);
        assert_eq!(operation["lines"][0]["cost_base"], 50_000);
        assert_eq!(operation["lines"][0]["source_operation_id"], bought["id"]);
        assert_eq!(
            consumptions(&app, operation).await,
            vec![(0, "1".to_owned(), 50_000)]
        );
        assert_eq!(
            open_item(&app, &token, "payable", &bought).await,
            (116_000, 116_000, 16_000)
        );
        assert_eq!(
            layers(&app, &bought).await,
            vec![(
                0,
                day("2027-01-10"),
                "3".to_owned(),
                150_000,
                "2".to_owned(),
                100_000
            )]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("2".to_owned(), 100_000));

        let (_, items) = get(&app, "/open-items?kind=payable", &token).await;
        let payment = json!({
            "date": "2027-02-06", "money_account_id": bank, "amount": 116_000,
            "allocations": [{ "open_item_id": items["open_items"][0]["id"], "amount": 116_000 }],
        });
        created(&app, "/payments", &token, "operation", &payment).await;

        let mut body = supplier_return("2027-02-07", &bought, json!([returned(0, "1")]));
        let before = snapshot(&app, &token).await;
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &body).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before);
        body["refund_account_id"] = json!(bank);
        let operation = created(&app, "/supplier-returns", &token, "operation", &body).await;
        assert_eq!(net(&operation, "inventory"), -50_000);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), -8_000);
        assert_eq!(operation["movements"][0]["amount"], 58_000);
        assert_eq!(operation["movements"][0]["amount_base"], 58_000);
        assert_eq!(balance(&app, &token, &bank).await, (-58_000, -58_000));
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 50_000));
    }
}

#[tokio::test]
async fn supplier_return_of_a_serial_unit() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let body = json!({
            "date": "2027-01-10", "currency": "MXN", "payment": credit(),
            "lines": [{
                "product_id": laptop, "quantity": "2", "unit_price": 1_000_000,
                "tax": "exempt", "serials": ["SN1", "SN2"],
            }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &body).await;
        sale(
            &app,
            &token,
            "2027-02-01",
            credit(),
            json!([{ "product_id": laptop, "quantity": "1", "unit_price": 1_500_000, "tax": "exempt", "serials": ["SN1"] }]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let sold_one = supplier_return(
            "2027-02-05",
            &bought,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        );
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &sold_one).await,
            409,
            "serial_unavailable",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let body = supplier_return(
            "2027-02-05",
            &bought,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN2"] }]),
        );
        let operation = created(&app, "/supplier-returns", &token, "operation", &body).await;
        assert_eq!(net(&operation, "inventory"), -1_000_000);
        assert_eq!(net(&operation, "accounts_payable"), 1_000_000);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 1_000_000)]
        );
        let mut statuses = serial_statuses(&app, &token, &laptop).await;
        statuses.sort();
        assert_eq!(
            statuses,
            vec![
                ("SN1".to_owned(), "sold".to_owned()),
                ("SN2".to_owned(), "returned".to_owned())
            ]
        );
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &body).await,
            409,
            "serial_unavailable",
        );
    }
}

#[tokio::test]
async fn second_return_of_a_returned_unit_stays_unavailable_after_its_serial_is_reused() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let buy = |date: &'static str, price: i64, serials: Value| {
            json!({
                "date": date, "currency": "MXN", "payment": credit(),
                "lines": [{
                    "product_id": laptop, "quantity": serials.as_array().unwrap().len().to_string(),
                    "unit_price": price, "tax": "exempt", "serials": serials,
                }],
            })
        };
        let first = created(
            &app,
            "/purchases",
            &token,
            "operation",
            &buy("2027-01-10", 1_000_000, json!(["SN1", "SN2"])),
        )
        .await;
        let one = json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]);
        let body = supplier_return("2027-01-20", &first, one.clone());
        created(&app, "/supplier-returns", &token, "operation", &body).await;
        let second = created(
            &app,
            "/purchases",
            &token,
            "operation",
            &buy("2027-01-25", 2_000_000, json!(["SN1"])),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let again = supplier_return("2027-02-01", &first, one.clone());
        assert_error(
            &app,
            post(&app, "/supplier-returns", &token, &again).await,
            409,
            "serial_unavailable",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let body = supplier_return("2027-02-01", &second, one);
        let operation = created(&app, "/supplier-returns", &token, "operation", &body).await;
        assert_eq!(net(&operation, "inventory"), -2_000_000, "{}", app.engine);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 2_000_000)]
        );
        let mut statuses = serial_statuses(&app, &token, &laptop).await;
        statuses.sort();
        assert_eq!(
            statuses,
            vec![
                ("SN1".to_owned(), "returned".to_owned()),
                ("SN1".to_owned(), "returned".to_owned()),
                ("SN2".to_owned(), "in_stock".to_owned())
            ]
        );
    }
}

#[tokio::test]
async fn return_before_sale_rejected() {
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
        let early = customer_return("2027-02-09", &sold, json!([returned(0, "1")]));
        let (status, body) = post(&app, "/customer-returns", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "before_source_date", "{}", app.engine);
        assert_eq!(
            body["message"], "date must not be before the date of the sale",
            "{}",
            app.engine
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = customer_return("2027-02-10", &sold, json!([returned(0, "1")]));
        let operation = created(&app, "/customer-returns", &token, "operation", &same_day).await;
        assert_eq!(operation["date"], "2027-02-10");
        assert_eq!(
            open_item(&app, &token, "receivable", &sold).await,
            (23_200, 23_200, 3_200)
        );
    }
}

#[tokio::test]
async fn supplier_return_before_purchase_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-02-10",
            credit(),
            json!([line(&cable, "5", 10_000, vat16())]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let early = supplier_return("2027-02-09", &bought, json!([returned(0, "1")]));
        let (status, body) = post(&app, "/supplier-returns", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "before_source_date", "{}", app.engine);
        assert_eq!(
            body["message"], "date must not be before the date of the purchase",
            "{}",
            app.engine
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = supplier_return("2027-02-10", &bought, json!([returned(0, "1")]));
        let operation = created(&app, "/supplier-returns", &token, "operation", &same_day).await;
        assert_eq!(operation["date"], "2027-02-10");
    }
}

#[tokio::test]
async fn supplier_return_dated_before_purchase_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let older = purchase(
            &app,
            &token,
            "2027-01-01",
            credit(),
            json!([line(&cable, "5", 10_000, json!("exempt"))]),
        )
        .await;
        let newer = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([line(&cable, "5", 20_000, json!("exempt"))]),
        )
        .await;

        let before = snapshot(&app, &token).await;
        let early = supplier_return("2027-01-05", &newer, json!([returned(0, "1")]));
        let (status, body) = post(&app, "/supplier-returns", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "before_source_date", "{}", app.engine);
        assert_eq!(
            body["message"], "date must not be before the date of the purchase",
            "{}",
            app.engine
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let from_older = supplier_return("2027-01-05", &older, json!([returned(0, "1")]));
        let operation = created(&app, "/supplier-returns", &token, "operation", &from_older).await;
        assert_eq!(net(&operation, "inventory"), -10_000, "{}", app.engine);
        assert_eq!(
            layers(&app, &older).await,
            vec![(
                0,
                day("2027-01-01"),
                "5".to_owned(),
                50_000,
                "4".to_owned(),
                40_000
            )]
        );
    }
}

#[tokio::test]
async fn supplier_return_of_a_unit_back_only_later_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let body = json!({
            "date": "2027-01-01", "currency": "MXN", "payment": credit(),
            "lines": [{
                "product_id": laptop, "quantity": "1", "unit_price": 1_000_000,
                "tax": "exempt", "serials": ["SN1"],
            }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &body).await;
        let sold = sale(
            &app,
            &token,
            "2027-01-05",
            credit(),
            json!([{ "product_id": laptop, "quantity": "1", "unit_price": 1_500_000, "tax": "exempt", "serials": ["SN1"] }]),
        )
        .await;
        let comeback = customer_return(
            "2027-01-20",
            &sold,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        );
        created(&app, "/customer-returns", &token, "operation", &comeback).await;

        let before = snapshot(&app, &token).await;
        let early = supplier_return(
            "2027-01-10",
            &bought,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        );
        let response = post(&app, "/supplier-returns", &token, &early).await;
        assert_eq!(
            response.1["message"], "serial SN1 was not in stock on 2027-01-10",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "serial_unavailable_at_date");
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = supplier_return(
            "2027-01-20",
            &bought,
            json!([{ "source_line_no": 0, "quantity": "1", "serials": ["SN1"] }]),
        );
        created(&app, "/supplier-returns", &token, "operation", &same_day).await;
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![("SN1".to_owned(), "returned".to_owned())]
        );
    }
}

#[tokio::test]
async fn return_before_sale_is_before_source_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let lines = json!([line(&cable, "2", 10_000, json!("exempt"))]);
        purchase(&app, &token, "2027-01-10", credit(), lines.clone()).await;
        let sold = sale(&app, &token, "2027-02-10", credit(), lines).await;

        let early = customer_return("2027-02-09", &sold, json!([returned(0, "1")]));
        let (status, body) = post(&app, "/customer-returns", &token, &early).await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(
            body,
            json!({
                "code": "before_source_date",
                "message": "date must not be before the date of the sale",
            }),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn supplier_return_of_used_stock_names_its_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = revenue_category(&app, &token).await;
        let cable = cable(&app, &token, &category).await;
        let bought = purchase(
            &app,
            &token,
            "2027-01-10",
            credit(),
            json!([
                line(&cable, "2", 10_000, json!("exempt")),
                line(&cable, "2", 10_000, json!("exempt")),
            ]),
        )
        .await;
        sale(
            &app,
            &token,
            "2027-01-11",
            credit(),
            json!([line(&cable, "2", 20_000, json!("exempt"))]),
        )
        .await;

        let body = supplier_return(
            "2027-01-12",
            &bought,
            json!([returned(1, "1"), returned(0, "1")]),
        );
        let response = post(&app, "/supplier-returns", &token, &body).await;
        assert_eq!(response.1["details"]["line"], 1, "{}", app.engine);
        assert_error(&app, response, 409, "layer_consumed");
    }
}

#[tokio::test]
async fn customer_return_serial_errors_name_their_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let lines = json!([
            { "product_id": laptop, "quantity": "1", "unit_price": 1_000, "tax": "exempt", "serials": ["SN1"] },
            { "product_id": laptop, "quantity": "2", "unit_price": 1_000, "tax": "exempt", "serials": ["SN2", "SN3"] },
        ]);
        purchase(&app, &token, "2027-01-10", credit(), lines.clone()).await;
        let sold = sale(&app, &token, "2027-01-11", credit(), lines).await;
        let back = |source_line_no: i32, serial: &str| json!({ "source_line_no": source_line_no, "quantity": "1", "serials": [serial] });
        let body = customer_return("2027-01-12", &sold, json!([back(1, "SN2")]));
        created(&app, "/customer-returns", &token, "operation", &body).await;

        for (serial, status, code) in [
            ("SN1", 422, "validation_error"),
            ("SN9", 422, "validation_error"),
            ("SN2", 409, "serial_unavailable"),
        ] {
            let lines = json!([back(0, "SN1"), back(1, serial)]);
            let body = customer_return("2027-01-13", &sold, lines);
            let response = post(&app, "/customer-returns", &token, &body).await;
            assert_eq!(response.1["details"]["line"], 1, "{}: {serial}", app.engine);
            assert_error(&app, response, status, code);
        }
    }
}
