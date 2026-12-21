mod common;

use common::{
    TestApp, account, assert_error, consumptions, created, engines, get, net, operations, patch,
    post, product, serial_movements, serial_statuses, stock, vat16,
};
use serde_json::{Value, json};

async fn receivables(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/open-items?kind=receivable", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"].as_array().unwrap().clone()
}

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

fn sale(lines: Value) -> Value {
    json!({
        "date": "2027-02-01",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": lines,
    })
}

fn sale_line(product_id: &str, quantity: &str, unit_price: i64) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit_price": unit_price, "tax": vat16() })
}

fn serial_sale_line(product_id: &str, quantity: &str, serials: Value) -> Value {
    json!({
        "product_id": product_id, "quantity": quantity, "unit_price": 5000, "tax": vat16(),
        "serials": serials,
    })
}

async fn sales_count(app: &TestApp, token: &str) -> usize {
    let (status, body) = get(app, "/operations?kind=sale", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operations"].as_array().unwrap().len()
}

#[tokio::test]
async fn credit_sale_posts_revenue_vat_cost_and_receivable() {
    for app in engines().await {
        let token = app.owner_token().await;
        let category = created(
            &app,
            "/categories",
            &token,
            "category",
            &json!({ "name": "Product sales", "level": "revenue" }),
        )
        .await;
        let revenue = category["id"].as_str().unwrap().to_owned();
        let cable = created(
            &app,
            "/products",
            &token,
            "product",
            &json!({ "name": "Cable", "kind": "resale", "unit": "pza", "revenue_category_id": revenue }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let customer = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Cliente", "kind": "customer" }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let purchase = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 50000, "tax": vat16() }],
        });
        created(&app, "/purchases", &token, "operation", &purchase).await;

        let body = json!({
            "date": "2027-02-01",
            "contact_id": customer,
            "currency": "MXN",
            "memo": "Counter sale",
            "payment": { "type": "credit", "due_date": "2027-03-01" },
            "lines": [sale_line(&cable, "1", 150_000)],
        });
        let (status, response) = post(&app, "/sales", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "sale");
        assert_eq!(operation["contact_id"], customer);
        assert_eq!(
            net(operation, "accounts_receivable"),
            174_000,
            "{}",
            app.engine
        );
        assert_eq!(net(operation, "revenue"), -150_000);
        assert_eq!(net(operation, "vat_output_pending"), -24_000);
        assert_eq!(net(operation, "cost_of_sales"), 50_000);
        assert_eq!(net(operation, "inventory"), -50_000);
        let entry = operation["entry"]["lines"].as_array().unwrap();
        assert_eq!(entry.len(), 5);
        let revenue_line = entry.iter().find(|l| l["account"] == "revenue").unwrap();
        assert_eq!(revenue_line["category_id"], revenue);
        let cost_line = entry
            .iter()
            .find(|l| l["account"] == "cost_of_sales")
            .unwrap();
        assert_eq!(cost_line["category_id"], Value::Null);
        let line = &operation["lines"][0];
        assert_eq!(line["cost_base"], 50_000);
        assert_eq!(line["category_id"], revenue);
        assert_eq!(line["subtotal_base"], 150_000);
        assert_eq!(line["tax_base"], 24_000);
        assert_eq!(line["total"], 174_000);
        assert_eq!(stock(&app, &token, &cable).await, ("1".to_owned(), 50_000));
        let items = receivables(&app, &token).await;
        assert_eq!(items.len(), 1, "{}", app.engine);
        assert_eq!(items[0]["operation_id"], operation["id"]);
        assert_eq!(items[0]["contact_id"], customer);
        assert_eq!(items[0]["original"], 174_000);
        assert_eq!(items[0]["outstanding"], 174_000);
        assert_eq!(items[0]["outstanding_base"], 174_000);
        assert_eq!(items[0]["vat_pending_base"], 24_000);
        assert_eq!(items[0]["due_date"], "2027-03-01");
        assert_eq!(
            consumptions(&app, operation).await,
            vec![(0, "1".to_owned(), 50_000)]
        );
        let id = operation["id"].as_str().unwrap();
        let (status, detail) = get(&app, &format!("/operations/{id}"), &token).await;
        assert_eq!(status, 200, "{}: {detail}", app.engine);
        assert_eq!(&detail["operation"], operation);
    }
}

#[tokio::test]
async fn sale_consumes_fifo_across_layers() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;
        buy(&app, &token, &cable, "10", 1200, "2027-01-06").await;

        let body = sale(json!([sale_line(&cable, "8", 2000)]));
        let (status, response) = post(&app, "/sales", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["lines"][0]["cost_base"], 6_100, "{}", app.engine);
        assert_eq!(net(operation, "cost_of_sales"), 6_100);
        assert_eq!(net(operation, "inventory"), -6_100);
        assert_eq!(
            consumptions(&app, operation).await,
            vec![(0, "5".to_owned(), 2_500), (0, "3".to_owned(), 3_600)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("7".to_owned(), 8_400));

        let body = sale(json!([sale_line(&cable, "7", 2000)]));
        let operation = created(&app, "/sales", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["cost_base"], 8_400, "{}", app.engine);
        assert_eq!(
            consumptions(&app, &operation).await,
            vec![(0, "7".to_owned(), 8_400)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn lines_of_one_sale_consume_from_what_the_earlier_lines_left() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-05").await;
        buy(&app, &token, &cable, "10", 1200, "2027-01-06").await;

        let body = sale(json!([
            sale_line(&cable, "3", 2000),
            sale_line(&cable, "4", 2000),
        ]));
        let operation = created(&app, "/sales", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["cost_base"], 1_500, "{}", app.engine);
        assert_eq!(operation["lines"][1]["cost_base"], 3_400);
        assert_eq!(net(&operation, "cost_of_sales"), 4_900);
        assert_eq!(
            consumptions(&app, &operation).await,
            vec![
                (0, "3".to_owned(), 1_500),
                (1, "2".to_owned(), 1_000),
                (1, "2".to_owned(), 2_400),
            ]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("8".to_owned(), 9_600));

        let body = sale(json!([
            sale_line(&cable, "5", 2000),
            sale_line(&cable, "4", 2000),
        ]));
        let response = post(&app, "/sales", &token, &body).await;
        assert_eq!(response.0, 409, "{}: {}", app.engine, response.1);
        assert_eq!(
            response.1["message"],
            "insufficient stock for Cable: 3 available"
        );
        assert_error(&app, response, 409, "insufficient_stock");
        assert_eq!(stock(&app, &token, &cable).await, ("8".to_owned(), 9_600));
        assert_eq!(sales_count(&app, &token).await, 1);
        assert_eq!(receivables(&app, &token).await.len(), 1);
    }
}

#[tokio::test]
async fn concurrent_sales_of_last_unit() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "1", 5000, "2027-01-10").await;
        let body = sale(json!([sale_line(&cable, "1", 9000)]));

        let (first, second) = tokio::join!(
            post(&app, "/sales", &token, &body),
            post(&app, "/sales", &token, &body)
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
        assert_eq!(sales_count(&app, &token).await, 1, "{}", app.engine);
        assert_eq!(receivables(&app, &token).await.len(), 1);
    }
}

#[tokio::test]
async fn serial_sale_rules() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let cable = product(&app, &token, "Cable", false).await;
        let purchase = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "16.666667",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": laptop, "quantity": "3", "unit_price": 2, "tax": "exempt",
                "serials": ["SN-1", "SN-2", "SN-3"],
            }],
        });
        created(&app, "/purchases", &token, "operation", &purchase).await;
        let rejected = [
            (
                json!([sale_line(&laptop, "1", 5000)]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "1", json!([]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "2", json!(["SN-1"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "1", json!(["SN-1", "SN-2"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "2", json!(["SN-1", " SN-1 "]))]),
                422,
                "validation_error",
            ),
            (
                json!([
                    serial_sale_line(&laptop, "1", json!(["SN-1"])),
                    serial_sale_line(&laptop, "1", json!(["SN-1"]))
                ]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "1.5", json!(["SN-1"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "1", json!(["  "]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&cable, "1", json!(["SN-1"]))]),
                422,
                "validation_error",
            ),
            (
                json!([serial_sale_line(&laptop, "1", json!(["SN-9"]))]),
                409,
                "serial_unavailable",
            ),
            (
                json!([serial_sale_line(&laptop, "2", json!(["SN-1", "SN-9"]))]),
                409,
                "serial_unavailable",
            ),
        ];
        for (lines, status, code) in rejected {
            let response = post(&app, "/sales", &token, &sale(lines)).await;
            assert_error(&app, response, status, code);
        }
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        assert_eq!(receivables(&app, &token).await.len(), 0);
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-2".to_owned(), "in_stock".to_owned()),
                ("SN-3".to_owned(), "in_stock".to_owned()),
            ]
        );

        let body = sale(json!([serial_sale_line(&laptop, "1", json!([" SN-2 "]))]));
        let operation = created(&app, "/sales", &token, "operation", &body).await;
        assert_eq!(operation["lines"][0]["cost_base"], 34, "{}", app.engine);
        assert_eq!(net(&operation, "cost_of_sales"), 34);
        assert_eq!(net(&operation, "inventory"), -34);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 34)]
        );
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-2".to_owned(), "sold".to_owned()),
                ("SN-3".to_owned(), "in_stock".to_owned()),
            ]
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("2".to_owned(), 66));

        let again = sale(json!([serial_sale_line(&laptop, "1", json!(["SN-2"]))]));
        assert_error(
            &app,
            post(&app, "/sales", &token, &again).await,
            409,
            "serial_unavailable",
        );
        let mixed = sale(json!([serial_sale_line(
            &laptop,
            "2",
            json!(["SN-1", "SN-2"])
        )]));
        assert_error(
            &app,
            post(&app, "/sales", &token, &mixed).await,
            409,
            "serial_unavailable",
        );
        assert_eq!(sales_count(&app, &token).await, 1);
        assert_eq!(stock(&app, &token, &laptop).await, ("2".to_owned(), 66));

        let both = sale(json!([serial_sale_line(
            &laptop,
            "2",
            json!(["SN-3", "SN-1"])
        )]));
        let operation = created(&app, "/sales", &token, "operation", &both).await;
        assert_eq!(operation["lines"][0]["cost_base"], 66, "{}", app.engine);
        assert_eq!(
            serial_movements(&app, &operation).await,
            vec![(0, "out".to_owned(), 33), (0, "out".to_owned(), 33)]
        );
        assert_eq!(stock(&app, &token, &laptop).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn cash_sale_in_usd_into_usd_account() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        buy(&app, &token, &cable, "10", 1000, "2027-01-10").await;
        let body = json!({
            "date": "2027-02-01",
            "currency": "USD",
            "rate": "17.5",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [sale_line(&cable, "2", 5000)],
        });
        let (status, response) = post(&app, "/sales", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["rate"], "17.500000");
        assert_eq!(net(operation, "money"), 203_000, "{}", app.engine);
        assert_eq!(net(operation, "accounts_receivable"), 0);
        assert_eq!(net(operation, "revenue"), -175_000);
        assert_eq!(net(operation, "vat_output_pending"), 0);
        assert_eq!(net(operation, "vat_output_collected"), -28_000);
        assert_eq!(net(operation, "cost_of_sales"), 2_000);
        assert_eq!(net(operation, "inventory"), -2_000);
        let lines = operation["entry"]["lines"].as_array().unwrap();
        assert!(
            lines
                .iter()
                .all(|l| l["account"] != "fx_gain" && l["account"] != "fx_loss")
        );
        let debit: i64 = lines.iter().map(|l| l["debit"].as_i64().unwrap()).sum();
        let credit: i64 = lines.iter().map(|l| l["credit"].as_i64().unwrap()).sum();
        assert_eq!(debit, credit);
        assert_eq!(operation["movements"][0]["amount"], 11_600);
        assert_eq!(operation["movements"][0]["amount_base"], 203_000);
        assert_eq!(operation["settlements"][0]["paid_base"], 203_000);
        assert_eq!(operation["settlements"][0]["vat_base"], 28_000);
        let items = receivables(&app, &token).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["original"], 11_600);
        assert_eq!(items[0]["outstanding"], 0);
        assert_eq!(items[0]["outstanding_base"], 0);
        assert_eq!(items[0]["vat_pending_base"], 0);
        let (_, open) = get(&app, "/open-items?kind=receivable&open=true", &token).await;
        assert_eq!(open["open_items"], json!([]));
        let (_, accounts) = get(&app, "/money-accounts", &token).await;
        let usd = accounts["money_accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == bank)
            .unwrap();
        assert_eq!(usd["balance"], 11_600, "{}", app.engine);
        assert_eq!(usd["balance_base"], 203_000);
    }
}

#[tokio::test]
async fn cash_sale_into_a_base_account_books_the_exchange_difference() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        buy(&app, &token, &cable, "10", 1000, "2027-01-10").await;
        let body = json!({
            "date": "2027-02-01",
            "currency": "USD",
            "rate": "17.5",
            "payment": { "type": "cash", "money_account_id": cash, "amount": 205_000 },
            "lines": [sale_line(&cable, "2", 5000)],
        });
        let operation = created(&app, "/sales", &token, "operation", &body).await;
        assert_eq!(net(&operation, "money"), 205_000, "{}", app.engine);
        assert_eq!(net(&operation, "accounts_receivable"), 0);
        assert_eq!(net(&operation, "fx_gain"), -2_000);
        assert_eq!(net(&operation, "vat_output_collected"), -28_000);
        let items = receivables(&app, &token).await;
        assert_eq!(items[0]["outstanding"], 0);
        assert_eq!(items[0]["outstanding_base"], 0);
    }
}

#[tokio::test]
async fn service_sale_has_no_cost() {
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
        let body = sale(json!([sale_line(&repair, "1.5", 80_000)]));
        let (status, response) = post(&app, "/sales", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["lines"][0]["cost_base"], 0);
        assert_eq!(operation["lines"][0]["subtotal"], 120_000);
        assert_eq!(net(operation, "revenue"), -120_000, "{}", app.engine);
        assert_eq!(net(operation, "vat_output_pending"), -19_200);
        assert_eq!(net(operation, "accounts_receivable"), 139_200);
        let accounts: Vec<&str> = operation["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["account"].as_str().unwrap())
            .collect();
        assert!(!accounts.contains(&"cost_of_sales") && !accounts.contains(&"inventory"));
        assert_eq!(stock(&app, &token, &repair).await, ("0".to_owned(), 0));
        assert!(consumptions(&app, operation).await.is_empty());
        let with_serials = sale(json!([serial_sale_line(&repair, "1", json!(["X"]))]));
        assert_error(
            &app,
            post(&app, "/sales", &token, &with_serials).await,
            422,
            "validation_error",
        );
        assert_eq!(sales_count(&app, &token).await, 1);
    }
}

#[tokio::test]
async fn sale_rejections_write_nothing() {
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
        let ghost = "00000000-0000-7000-8000-000000000000";
        let line = || json!([sale_line(&cable, "1", 1000)]);
        let with = |key: &str, value: Value| {
            let mut body = sale(line());
            body[key] = value;
            body
        };
        let cases = [
            (sale(json!([])), 422, "validation_error"),
            (
                sale(json!([sale_line(&idle, "1", 1000)])),
                422,
                "validation_error",
            ),
            (
                sale(json!([sale_line(ghost, "1", 1000)])),
                422,
                "validation_error",
            ),
            (
                sale(json!([sale_line(&cable, "0", 1000)])),
                422,
                "validation_error",
            ),
            (
                sale(json!([sale_line(&cable, "1", -5)])),
                422,
                "validation_error",
            ),
            (
                sale(json!([sale_line(&cable, "0.001", 1)])),
                422,
                "validation_error",
            ),
            (with("contact_id", json!(ghost)), 422, "validation_error"),
            (with("currency", json!("USD")), 422, "validation_error"),
            (with("rate", json!("17.5")), 422, "validation_error"),
            (with("date", json!("2027-02-30")), 422, "validation_error"),
            (
                with(
                    "payment",
                    json!({ "type": "credit", "due_date": "2027-01-01" }),
                ),
                422,
                "validation_error",
            ),
            (
                with(
                    "payment",
                    json!({ "type": "cash", "money_account_id": ghost }),
                ),
                422,
                "validation_error",
            ),
            (
                sale(json!([sale_line(&cable, "6", 1000)])),
                409,
                "insufficient_stock",
            ),
        ];
        for (body, status, code) in cases {
            let response = post(&app, "/sales", &token, &body).await;
            assert_error(&app, response, status, code);
        }
        assert_eq!(sales_count(&app, &token).await, 0, "{}", app.engine);
        assert_eq!(receivables(&app, &token).await.len(), 0);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));
    }
}

#[tokio::test]
async fn viewer_cannot_sell() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let cable = product(&app, &owner, "Cable", false).await;
        buy(&app, &owner, &cable, "5", 500, "2027-01-05").await;
        let viewer = app.viewer_token().await;
        let body = sale(json!([sale_line(&cable, "1", 1000)]));
        assert_error(
            &app,
            post(&app, "/sales", &viewer, &body).await,
            403,
            "forbidden",
        );
        assert_error(
            &app,
            post(&app, "/sales", &viewer, &json!({})).await,
            403,
            "forbidden",
        );
        assert_eq!(sales_count(&app, &owner).await, 0, "{}", app.engine);
        let bookkeeper = app.bookkeeper_token().await;
        let (status, _) = post(&app, "/sales", &bookkeeper, &body).await;
        assert_eq!(status, 201, "{}", app.engine);
    }
}

fn dated_sale(date: &str, lines: Value) -> Value {
    json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": lines,
    })
}

#[tokio::test]
async fn backdated_sale_before_purchase_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 500, "2027-01-10").await;

        let early = dated_sale("2027-01-05", json!([sale_line(&cable, "1", 2000)]));
        let response = post(&app, "/sales", &token, &early).await;
        assert_eq!(
            response.1["message"], "insufficient stock for Cable on 2027-01-05: 0 available",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock_at_date");
        assert_eq!(sales_count(&app, &token).await, 0);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 2_500));

        let same_day = dated_sale("2027-01-10", json!([sale_line(&cable, "1", 2000)]));
        let (status, body) = post(&app, "/sales", &token, &same_day).await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 2_000));
    }
}

#[tokio::test]
async fn backdated_sale_cannot_take_stock_used_later() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 100, "2027-01-01").await;
        buy(&app, &token, &cable, "5", 200, "2027-01-10").await;
        let later = created(
            &app,
            "/sales",
            &token,
            "operation",
            &dated_sale("2027-01-20", json!([sale_line(&cable, "5", 1000)])),
        )
        .await;
        assert_eq!(later["lines"][0]["cost_base"], 500, "{}", app.engine);
        let before = consumptions(&app, &later).await;
        assert_eq!(before, vec![(0, "5".to_owned(), 500)]);

        let backdated = dated_sale("2027-01-05", json!([sale_line(&cable, "3", 1000)]));
        let response = post(&app, "/sales", &token, &backdated).await;
        assert_eq!(
            response.1["message"], "insufficient stock for Cable on 2027-01-05: 0 available",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock_at_date");

        let id = later["id"].as_str().unwrap();
        let (status, detail) = get(&app, &format!("/operations/{id}"), &token).await;
        assert_eq!(status, 200, "{}: {detail}", app.engine);
        assert_eq!(detail["operation"], later);
        assert_eq!(consumptions(&app, &later).await, before);
        assert_eq!(sales_count(&app, &token).await, 1);
        assert_eq!(stock(&app, &token, &cable).await, ("5".to_owned(), 1_000));

        let too_much = dated_sale("2027-01-25", json!([sale_line(&cable, "6", 1000)]));
        let response = post(&app, "/sales", &token, &too_much).await;
        assert_eq!(
            response.1["message"],
            "insufficient stock for Cable: 5 available"
        );
        assert_error(&app, response, 409, "insufficient_stock");
    }
}

#[tokio::test]
async fn backdated_sale_takes_what_later_sales_left_of_older_layers() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 100, "2027-01-01").await;
        buy(&app, &token, &cable, "5", 200, "2027-01-10").await;
        let later = created(
            &app,
            "/sales",
            &token,
            "operation",
            &dated_sale("2027-01-20", json!([sale_line(&cable, "4", 1000)])),
        )
        .await;
        assert_eq!(later["lines"][0]["cost_base"], 400, "{}", app.engine);

        let backdated = created(
            &app,
            "/sales",
            &token,
            "operation",
            &dated_sale("2027-01-05", json!([sale_line(&cable, "1", 1000)])),
        )
        .await;
        assert_eq!(backdated["lines"][0]["cost_base"], 100, "{}", app.engine);

        let more = dated_sale("2027-01-05", json!([sale_line(&cable, "2", 1000)]));
        let response = post(&app, "/sales", &token, &more).await;
        assert_eq!(
            response.1["message"], "insufficient stock for Cable on 2027-01-05: 0 available",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock_at_date");
    }
}

#[tokio::test]
async fn backdated_sale_takes_only_older_layers() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "5", 100, "2027-01-01").await;
        buy(&app, &token, &cable, "5", 200, "2027-01-10").await;

        let operation = created(
            &app,
            "/sales",
            &token,
            "operation",
            &dated_sale("2027-01-05", json!([sale_line(&cable, "2", 1000)])),
        )
        .await;
        assert_eq!(operation["lines"][0]["cost_base"], 200, "{}", app.engine);
        assert_eq!(net(&operation, "cost_of_sales"), 200);
        assert_eq!(
            consumptions(&app, &operation).await,
            vec![(0, "2".to_owned(), 200)]
        );
        assert_eq!(stock(&app, &token, &cable).await, ("8".to_owned(), 1_300));
    }
}

#[tokio::test]
async fn serial_sold_before_it_arrived_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let laptop = product(&app, &token, "Laptop", true).await;
        let purchase = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": laptop, "quantity": "2", "unit_price": 1000, "tax": "exempt",
                "serials": ["SN-1", "SN-2"],
            }],
        });
        created(&app, "/purchases", &token, "operation", &purchase).await;

        let early = dated_sale(
            "2027-01-09",
            json!([serial_sale_line(&laptop, "1", json!(["SN-1"]))]),
        );
        let response = post(&app, "/sales", &token, &early).await;
        assert_eq!(
            response.1["message"], "serial SN-1 was not in stock on 2027-01-09",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "serial_unavailable_at_date");
        assert_eq!(sales_count(&app, &token).await, 0);
        assert_eq!(
            serial_statuses(&app, &token, &laptop).await,
            vec![
                ("SN-1".to_owned(), "in_stock".to_owned()),
                ("SN-2".to_owned(), "in_stock".to_owned()),
            ]
        );

        let sold = created(
            &app,
            "/sales",
            &token,
            "operation",
            &dated_sale(
                "2027-01-12",
                json!([serial_sale_line(&laptop, "1", json!(["SN-1"]))]),
            ),
        )
        .await;
        let comeback = json!({
            "date": "2027-01-20",
            "sale_id": sold["id"],
            "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["SN-1"] }],
        });
        created(&app, "/customer-returns", &token, "operation", &comeback).await;

        let between = dated_sale(
            "2027-01-15",
            json!([serial_sale_line(&laptop, "2", json!(["SN-2", "SN-1"]))]),
        );
        let response = post(&app, "/sales", &token, &between).await;
        assert_eq!(
            response.1["message"], "serial SN-1 was not in stock on 2027-01-15",
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "serial_unavailable_at_date");

        let after = dated_sale(
            "2027-01-20",
            json!([serial_sale_line(&laptop, "1", json!(["SN-1"]))]),
        );
        let (status, body) = post(&app, "/sales", &token, &after).await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
    }
}

#[tokio::test]
async fn second_sale_line_short_names_line_1() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bolt = product(&app, &token, "Bolt", false).await;
        buy(&app, &token, &cable, "3", 500, "2027-01-05").await;
        buy(&app, &token, &bolt, "3", 500, "2027-01-05").await;

        let body = sale(json!([
            sale_line(&cable, "1", 2000),
            sale_line(&bolt, "5", 2000),
        ]));
        let response = post(&app, "/sales", &token, &body).await;
        assert_eq!(
            response.1["details"],
            json!({ "line": 1 }),
            "{}",
            app.engine
        );
        assert_error(&app, response, 409, "insufficient_stock");
    }
}
