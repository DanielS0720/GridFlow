mod common;

use common::{
    TestApp, account, assert_error, category_id, created, engines, get, net, operations, patch,
    post, vat16,
};
use serde_json::{Value, json};

const GHOST: &str = "00000000-0000-7000-8000-000000000000";

async fn payables(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/open-items?kind=payable", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"].as_array().unwrap().clone()
}

fn expense(lines: Value) -> Value {
    json!({
        "date": "2027-01-10",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": lines,
    })
}

fn line(category: &str, subtotal: i64) -> Value {
    json!({ "category_id": category, "description": "Renta", "subtotal": subtotal, "tax": vat16() })
}

fn exempt_line(category: &str, subtotal: i64) -> Value {
    json!({ "category_id": category, "description": "ISR", "subtotal": subtotal, "tax": "exempt" })
}

fn with_category(operation: &Value) -> Vec<(String, String, i64)> {
    let mut found: Vec<(String, String, i64)> = operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| !l["category_id"].is_null())
        .map(|l| {
            (
                l["account"].as_str().unwrap().to_owned(),
                l["category_id"].as_str().unwrap().to_owned(),
                l["debit"].as_i64().unwrap() - l["credit"].as_i64().unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

#[tokio::test]
async fn credit_expense_posts_to_category_level() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let landlord = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Arrendadora", "kind": "supplier" }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = json!({
            "date": "2027-01-10",
            "contact_id": landlord,
            "currency": "MXN",
            "memo": "  Renta enero  ",
            "payment": { "type": "credit", "due_date": "2027-01-31" },
            "lines": [{
                "category_id": rent,
                "description": " Renta de oficina ",
                "subtotal": 1_000_000,
                "tax": vat16(),
            }],
        });
        let (status, response) = post(&app, "/expenses", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "expense");
        assert_eq!(operation["status"], "active");
        assert_eq!(operation["date"], "2027-01-10");
        assert_eq!(operation["contact_id"], landlord);
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(operation["memo"], "Renta enero");
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(operation["entry"]["memo"], "Renta enero");
        assert_eq!(net(operation, "operating_expenses"), 1_000_000);
        assert_eq!(net(operation, "vat_input_pending"), 160_000);
        assert_eq!(net(operation, "accounts_payable"), -1_160_000);
        assert_eq!(
            with_category(operation),
            vec![("operating_expenses".to_owned(), rent.clone(), 1_000_000)],
            "{}",
            app.engine
        );
        let lines = operation["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 1);
        let expected = json!({
            "line_no": 0,
            "product_id": null,
            "category_id": rent,
            "fixed_asset_id": null,
            "description": "Renta de oficina",
            "quantity": null,
            "unit_price": null,
            "subtotal": 1_000_000,
            "treatment": vat16(),
            "tax": 160_000,
            "total": 1_160_000,
            "subtotal_base": 1_000_000,
            "tax_base": 160_000,
            "cost_base": 0,
            "source_operation_id": null,
            "source_line_no": null,
        });
        assert_eq!(lines[0], expected, "{}", app.engine);
        assert_eq!(operation["settlements"], json!([]));
        assert_eq!(operation["movements"], json!([]));
        let items = payables(&app, &token).await;
        assert_eq!(items.len(), 1, "{}", app.engine);
        assert_eq!(items[0]["operation_id"], operation["id"]);
        assert_eq!(items[0]["contact_id"], landlord);
        assert_eq!(items[0]["original"], 1_160_000);
        assert_eq!(items[0]["outstanding"], 1_160_000);
        assert_eq!(items[0]["outstanding_base"], 1_160_000);
        assert_eq!(items[0]["vat_pending_base"], 160_000);
        assert_eq!(items[0]["due_date"], "2027-01-31");
        let id = operation["id"].as_str().unwrap();
        let (status, detail) = get(&app, &format!("/operations/{id}"), &token).await;
        assert_eq!(status, 200, "{}: {detail}", app.engine);
        assert_eq!(&detail["operation"], operation);
        let (_, listed) = get(&app, "/operations?kind=expense", &token).await;
        assert_eq!(listed["operations"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn isr_payment_as_income_tax_expense() {
    for app in engines().await {
        let token = app.owner_token().await;
        let isr = category_id(&app, &token, "income_tax", "ISR").await;
        let body = expense(json!([exempt_line(&isr, 250_000)]));
        let operation = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(net(&operation, "income_tax"), 250_000, "{}", app.engine);
        assert_eq!(net(&operation, "accounts_payable"), -250_000);
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(
            with_category(&operation),
            vec![("income_tax".to_owned(), isr.clone(), 250_000)]
        );
        assert_eq!(operation["lines"][0]["treatment"], "exempt");
        assert_eq!(operation["lines"][0]["tax"], 0);
        assert_eq!(operation["lines"][0]["total"], 250_000);
        let items = payables(&app, &token).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["original"], 250_000);
        assert_eq!(items[0]["vat_pending_base"], 0);
    }
}

#[tokio::test]
async fn each_line_posts_to_the_account_of_its_category_level() {
    for app in engines().await {
        let token = app.owner_token().await;
        let freight = category_id(&app, &token, "cost_of_sales", "Fletes de compra").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let ads = category_id(&app, &token, "operating_expenses", "Publicidad").await;
        let interest = category_id(&app, &token, "other_expenses", "Intereses pagados").await;
        let isr = category_id(&app, &token, "income_tax", "ISR").await;
        let body = expense(json!([
            exempt_line(&freight, 40_000),
            line(&rent, 100_000),
            line(&ads, 50_000),
            exempt_line(&interest, 30_000),
            exempt_line(&isr, 10_000),
        ]));
        let operation = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(net(&operation, "cost_of_sales"), 40_000, "{}", app.engine);
        assert_eq!(net(&operation, "operating_expenses"), 150_000);
        assert_eq!(net(&operation, "other_expenses"), 30_000);
        assert_eq!(net(&operation, "income_tax"), 10_000);
        assert_eq!(net(&operation, "vat_input_pending"), 24_000);
        assert_eq!(net(&operation, "accounts_payable"), -254_000);
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 7);
        let mut expected = vec![
            ("cost_of_sales".to_owned(), freight.clone(), 40_000),
            ("operating_expenses".to_owned(), rent.clone(), 100_000),
            ("operating_expenses".to_owned(), ads.clone(), 50_000),
            ("other_expenses".to_owned(), interest.clone(), 30_000),
            ("income_tax".to_owned(), isr.clone(), 10_000),
        ];
        expected.sort();
        assert_eq!(with_category(&operation), expected, "{}", app.engine);
        let categories: Vec<&Value> = operation["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| &l["category_id"])
            .collect();
        assert_eq!(
            categories,
            vec![
                &json!(freight),
                &json!(rent),
                &json!(ads),
                &json!(interest),
                &json!(isr)
            ]
        );
        let numbers: Vec<i64> = operation["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["line_no"].as_i64().unwrap())
            .collect();
        assert_eq!(numbers, vec![0, 1, 2, 3, 4]);
        let items = payables(&app, &token).await;
        assert_eq!(items[0]["original"], 254_000);
        assert_eq!(items[0]["vat_pending_base"], 24_000);
    }
}

#[tokio::test]
async fn foreign_currency_expense_converts_each_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let bank = category_id(&app, &token, "operating_expenses", "Comisiones bancarias").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "17.5",
            "payment": { "type": "credit" },
            "lines": [line(&rent, 1_000), exempt_line(&bank, 333)],
        });
        let operation = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(operation["currency"], "USD");
        assert_eq!(operation["rate"], "17.500000");
        let lines = operation["lines"].as_array().unwrap();
        assert_eq!(lines[0]["subtotal"], 1_000, "{}", app.engine);
        assert_eq!(lines[0]["subtotal_base"], 17_500);
        assert_eq!(lines[0]["tax"], 160);
        assert_eq!(lines[0]["tax_base"], 2_800);
        assert_eq!(lines[0]["total"], 1_160);
        assert_eq!(lines[1]["subtotal_base"], 5_828);
        assert_eq!(lines[1]["tax_base"], 0);
        assert_eq!(net(&operation, "operating_expenses"), 23_328);
        assert_eq!(net(&operation, "vat_input_pending"), 2_800);
        assert_eq!(net(&operation, "accounts_payable"), -26_128);
        let items = payables(&app, &token).await;
        assert_eq!(items[0]["currency"], "USD");
        assert_eq!(items[0]["original"], 1_493);
        assert_eq!(items[0]["outstanding"], 1_493);
        assert_eq!(items[0]["outstanding_base"], 26_128);
        assert_eq!(items[0]["vat_pending_base"], 2_800);
    }
}

#[tokio::test]
async fn cash_expense_settles_immediately() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": cash },
            "lines": [line(&rent, 1_000_000)],
        });
        let operation = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(operation["kind"], "expense");
        assert_eq!(
            net(&operation, "operating_expenses"),
            1_000_000,
            "{}",
            app.engine
        );
        assert_eq!(net(&operation, "money"), -1_160_000);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), 160_000);
        let entry_lines = operation["entry"]["lines"].as_array().unwrap();
        let debit: i64 = entry_lines
            .iter()
            .map(|l| l["debit"].as_i64().unwrap())
            .sum();
        let credit: i64 = entry_lines
            .iter()
            .map(|l| l["credit"].as_i64().unwrap())
            .sum();
        assert_eq!(debit, credit);
        assert!(
            entry_lines
                .iter()
                .all(|l| l["account"] != "fx_gain" && l["account"] != "fx_loss")
        );
        assert_eq!(
            with_category(&operation),
            vec![("operating_expenses".to_owned(), rent.clone(), 1_000_000)]
        );
        assert_eq!(operation["movements"].as_array().unwrap().len(), 1);
        assert_eq!(operation["movements"][0]["money_account_id"], cash);
        assert_eq!(operation["movements"][0]["amount"], -1_160_000);
        assert_eq!(operation["movements"][0]["amount_base"], -1_160_000);
        assert_eq!(operation["settlements"].as_array().unwrap().len(), 1);
        assert_eq!(operation["settlements"][0]["amount"], 1_160_000);
        assert_eq!(operation["settlements"][0]["paid_base"], 1_160_000);
        assert_eq!(operation["settlements"][0]["vat_base"], 160_000);
        let items = payables(&app, &token).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["original"], 1_160_000);
        assert_eq!(items[0]["outstanding"], 0);
        assert_eq!(items[0]["outstanding_base"], 0);
        assert_eq!(items[0]["vat_pending_base"], 0);
        let (_, open) = get(&app, "/open-items?kind=payable&open=true", &token).await;
        assert_eq!(open["open_items"], json!([]));
        let (_, accounts) = get(&app, "/money-accounts", &token).await;
        assert_eq!(accounts["money_accounts"][0]["balance"], -1_160_000);
    }
}

#[tokio::test]
async fn usd_cash_expense_from_mxn_account_books_the_exchange_loss() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "USD",
            "rate": "17.500000",
            "payment": { "type": "cash", "money_account_id": bank, "amount": 205_000 },
            "lines": [line(&rent, 10_000)],
        });
        let operation = created(&app, "/expenses", &token, "operation", &body).await;
        assert_eq!(
            net(&operation, "operating_expenses"),
            175_000,
            "{}",
            app.engine
        );
        assert_eq!(net(&operation, "vat_input_pending"), 0);
        assert_eq!(net(&operation, "vat_input_paid"), 28_000);
        assert_eq!(net(&operation, "money"), -205_000);
        assert_eq!(net(&operation, "accounts_payable"), 0);
        assert_eq!(net(&operation, "fx_loss"), 2_000);
        assert_eq!(net(&operation, "fx_gain"), 0);
        assert_eq!(operation["settlements"][0]["paid_base"], 205_000);
        let items = payables(&app, &token).await;
        assert_eq!(items[0]["original"], 11_600);
        assert_eq!(items[0]["outstanding"], 0);
        assert_eq!(items[0]["outstanding_base"], 0);
        assert_eq!(items[0]["vat_pending_base"], 0);
    }
}

#[tokio::test]
async fn revenue_category_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let earned = category_id(&app, &token, "other_income", "Intereses ganados").await;
        for category in [&sales, &earned] {
            let response = post(
                &app,
                "/expenses",
                &token,
                &expense(json!([line(category, 1_000)])),
            )
            .await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(operations(&app, &token).await.len(), 0, "{}", app.engine);
        assert_eq!(payables(&app, &token).await.len(), 0);
    }
}

#[tokio::test]
async fn rejected_expenses_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let idle = category_id(&app, &token, "operating_expenses", "Publicidad").await;
        let (status, _) = patch(
            &app,
            &format!("/categories/{idle}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200, "{}", app.engine);
        let supplier = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Baja", "kind": "supplier" }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (status, _) = patch(
            &app,
            &format!("/contacts/{supplier}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200);
        let cash = account(&app, &token, "Caja", "MXN").await;
        let good = || line(&rent, 1_000);
        let with = |key: &str, value: Value| {
            let mut body = expense(json!([good()]));
            body[key] = value;
            body
        };
        let with_line = |key: &str, value: Value| {
            let mut one = good();
            one[key] = value;
            expense(json!([one]))
        };
        let cases = [
            (expense(json!([])), "needs 1 to 200 lines"),
            (
                expense(Value::Array(vec![good(); 201])),
                "needs 1 to 200 lines",
            ),
            (
                expense(json!([line(GHOST, 1_000)])),
                "category_id does not exist",
            ),
            (
                expense(json!([line(&sales, 1_000)])),
                "must be of an expense level",
            ),
            (
                expense(json!([line(&idle, 1_000)])),
                "each category must be active",
            ),
            (
                expense(json!([good(), line(&sales, 1_000)])),
                "must be of an expense level",
            ),
            (
                expense(json!([line(&rent, 0)])),
                "subtotal must be positive",
            ),
            (
                expense(json!([line(&rent, -500)])),
                "subtotal must be positive",
            ),
            (
                with_line("description", json!("   ")),
                "description must be between 1 and 200 characters",
            ),
            (
                with_line("description", json!("x".repeat(201))),
                "description must be between 1 and 200 characters",
            ),
            (
                with_line("description", json!("two\nlines")),
                "description must not contain control characters",
            ),
            (with_line("quantity", json!("1")), "quantity"),
            (
                expense(json!([{ "category_id": rent, "subtotal": 1_000, "tax": vat16() }])),
                "description",
            ),
            (
                expense(
                    json!([{ "category_id": rent, "description": "Renta", "subtotal": 1_000 }]),
                ),
                "tax",
            ),
            (with_line("subtotal", json!("1000")), "subtotal"),
            (
                with("contact_id", json!(GHOST)),
                "contact_id does not exist",
            ),
            (
                with("contact_id", json!(supplier)),
                "contact_id must be an active contact",
            ),
            (
                with(
                    "payment",
                    json!({ "type": "credit", "due_date": "2027-01-09" }),
                ),
                "payment.due_date must not be before the date",
            ),
            (with("rate", json!("17.5")), "rate must be left out"),
            (with("currency", json!("USD")), "rate is required"),
            (with("currency", json!("XXX1")), "ISO 4217"),
            (
                with("memo", json!("m".repeat(501))),
                "memo must be at most 500",
            ),
            (
                with(
                    "payment",
                    json!({ "type": "cash", "money_account_id": GHOST }),
                ),
                "payment.money_account_id does not exist",
            ),
            (
                with(
                    "payment",
                    json!({ "type": "cash", "money_account_id": cash, "amount": 1_000 }),
                ),
                "the amount must equal the sum of the allocations",
            ),
            (
                {
                    let mut body = expense(json!([good()]));
                    body["currency"] = json!("USD");
                    body["rate"] = json!("17.5");
                    body["payment"] = json!({ "type": "cash", "money_account_id": cash });
                    body
                },
                "payment.amount is required",
            ),
            (
                {
                    let mut body = expense(json!([exempt_line(&rent, i64::MAX)]));
                    body["currency"] = json!("USD");
                    body["rate"] = json!("17.5");
                    body
                },
                "amount out of range",
            ),
            (
                expense(json!([exempt_line(&rent, i64::MAX), exempt_line(&rent, 1)])),
                "amount out of range",
            ),
        ];
        for (body, fragment) in cases {
            let (status, response) = post(&app, "/expenses", &token, &body).await;
            assert_error(&app, (status, response.clone()), 422, "validation_error");
            let message = response["message"].as_str().unwrap();
            assert!(
                message.contains(fragment),
                "{}: {message:?} should mention {fragment:?}",
                app.engine
            );
        }
        assert_eq!(operations(&app, &token).await.len(), 0, "{}", app.engine);
        assert_eq!(payables(&app, &token).await.len(), 0);
        let (_, accounts) = get(&app, "/money-accounts", &token).await;
        assert_eq!(accounts["money_accounts"][0]["balance"], 0);
        let (status, response) = post(&app, "/expenses", &token, &expense(json!([good()]))).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(operations(&app, &token).await.len(), 1);
        assert_eq!(payables(&app, &token).await.len(), 1);
    }
}

#[tokio::test]
async fn viewer_cannot_record_an_expense() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let rent = category_id(&app, &owner, "operating_expenses", "Renta").await;
        let viewer = app.viewer_token().await;
        let body = expense(json!([line(&rent, 1_000)]));
        assert_error(
            &app,
            post(&app, "/expenses", &viewer, &body).await,
            403,
            "forbidden",
        );
        assert_error(
            &app,
            post(&app, "/expenses", &viewer, &json!({})).await,
            403,
            "forbidden",
        );
        assert_eq!(operations(&app, &viewer).await.len(), 0, "{}", app.engine);
        assert_eq!(payables(&app, &viewer).await.len(), 0);
        let bookkeeper = app.bookkeeper_token().await;
        let (status, response) = post(&app, "/expenses", &bookkeeper, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let listed = operations(&app, &viewer).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["kind"], "expense");
        assert_eq!(payables(&app, &viewer).await.len(), 1);
    }
}

#[tokio::test]
async fn an_expense_needs_a_signed_in_user() {
    for app in engines().await {
        let rent = {
            let owner = app.owner_token().await;
            category_id(&app, &owner, "operating_expenses", "Renta").await
        };
        let body = expense(json!([line(&rent, 1_000)]));
        assert_error(
            &app,
            post(&app, "/expenses", "not-a-token", &body).await,
            401,
            "unauthenticated",
        );
        assert_eq!(operations(&app, &app.owner_token().await).await.len(), 0);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_expenses() {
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
        let post = &document["paths"]["/api/v1/expenses"]["post"];
        assert!(post.is_object(), "{}", app.engine);
        assert_eq!(post["tags"], json!(["expenses"]));
        assert_eq!(post["security"], json!([{ "bearer": [] }]));
        assert!(post["responses"]["201"].is_object());
        for status in ["401", "403", "409", "422", "500"] {
            assert!(post["responses"][status].is_object(), "{status}");
        }
        let line = &document["components"]["schemas"]["ExpenseLine"];
        let mut fields: Vec<&str> = line["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            vec!["category_id", "description", "subtotal", "tax"]
        );
        let request = &document["components"]["schemas"]["ExpenseRequest"];
        let mut fields: Vec<&str> = request["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        fields.sort_unstable();
        assert_eq!(fields, vec!["currency", "date", "lines", "payment"]);
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|t| t["name"] == "expenses"));
    }
}
