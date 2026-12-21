mod common;

use common::{
    TestApp, account, assert_error, category_id, created, engines, get, net, patch, post, product,
    vat16,
};
use serde_json::{Value, json};

const GHOST: &str = "00000000-0000-7000-8000-000000000000";

async fn open_items(app: &TestApp, token: &str, kind: &str) -> Vec<Value> {
    let (status, body) = get(app, &format!("/open-items?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"].as_array().unwrap().clone()
}

async fn item_of(app: &TestApp, token: &str, kind: &str, operation: &Value) -> Value {
    open_items(app, token, kind)
        .await
        .into_iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap()
}

async fn snapshot(app: &TestApp, token: &str) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    json!({
        "operations": operations,
        "accounts": accounts,
        "receivables": open_items(app, token, "receivable").await,
        "payables": open_items(app, token, "payable").await,
    })
}

async fn balance(app: &TestApp, token: &str, account_id: &str) -> (i64, i64) {
    let (_, body) = get(app, "/money-accounts", token).await;
    let found = body["money_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == account_id)
        .unwrap();
    (
        found["balance"].as_i64().unwrap(),
        found["balance_base"].as_i64().unwrap(),
    )
}

async fn service(app: &TestApp, token: &str) -> String {
    let body = json!({ "name": "Repair", "kind": "service", "unit": "hr" });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

async fn credit_sale(
    app: &TestApp,
    token: &str,
    service_id: &str,
    currency: &str,
    rate: Option<&str>,
    subtotal: i64,
    contact: Option<&str>,
) -> Value {
    let mut body = json!({
        "date": "2027-02-01",
        "currency": currency,
        "payment": { "type": "credit" },
        "lines": [{ "product_id": service_id, "quantity": "1", "unit_price": subtotal, "tax": vat16() }],
    });
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    if let Some(contact) = contact {
        body["contact_id"] = json!(contact);
    }
    created(app, "/sales", token, "operation", &body).await
}

async fn credit_expense(
    app: &TestApp,
    token: &str,
    currency: &str,
    rate: Option<&str>,
    subtotal: i64,
) -> Value {
    credit_expense_on(app, token, currency, rate, subtotal, "2027-02-01").await
}

async fn credit_expense_on(
    app: &TestApp,
    token: &str,
    currency: &str,
    rate: Option<&str>,
    subtotal: i64,
    date: &str,
) -> Value {
    let rent = category_id(app, token, "operating_expenses", "Renta").await;
    let mut body = json!({
        "date": date,
        "currency": currency,
        "payment": { "type": "credit" },
        "lines": [{ "category_id": rent, "description": "Servicio", "subtotal": subtotal, "tax": vat16() }],
    });
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    created(app, "/expenses", token, "operation", &body).await
}

async fn contact(app: &TestApp, token: &str, name: &str) -> String {
    let body = json!({ "name": name, "kind": "both" });
    let contact = created(app, "/contacts", token, "contact", &body).await;
    contact["id"].as_str().unwrap().to_owned()
}

fn settlement(
    money_account_id: &str,
    amount: i64,
    rate: Option<&str>,
    allocations: &[(&str, i64)],
) -> Value {
    let mut body = json!({
        "date": "2027-02-10",
        "money_account_id": money_account_id,
        "amount": amount,
        "allocations": allocations
            .iter()
            .map(|(id, amount)| json!({ "open_item_id": id, "amount": amount }))
            .collect::<Vec<_>>(),
    });
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    body
}

fn id(value: &Value) -> &str {
    value["id"].as_str().unwrap()
}

fn assert_message(app: &TestApp, response: (u16, Value), message: &str) {
    assert_eq!(response.0, 422, "{}: {}", app.engine, response.1);
    assert_eq!(response.1["code"], "validation_error", "{}", app.engine);
    assert_eq!(response.1["message"], message, "{}", app.engine);
}

#[tokio::test]
async fn partial_usd_collections_clear_exactly() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        let sale = credit_sale(&app, &token, &repair, "USD", Some("17"), 100_000, None).await;
        assert_eq!(
            net(&sale, "accounts_receivable"),
            1_972_000,
            "{}",
            app.engine
        );
        assert_eq!(net(&sale, "vat_output_pending"), -272_000);
        let item = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(item["original"], 116_000);
        assert_eq!(item["outstanding_base"], 1_972_000);
        assert_eq!(item["vat_pending_base"], 272_000);
        let item_id = id(&item);

        let body = settlement(&bank, 58_000, Some("18"), &[(item_id, 58_000)]);
        let (status, response) = post(&app, "/collections", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let first = &response["operation"];
        assert_eq!(first["kind"], "collection");
        assert_eq!(first["status"], "active");
        assert_eq!(first["date"], "2027-02-10");
        assert_eq!(first["contact_id"], Value::Null);
        assert_eq!(first["currency"], "USD");
        assert_eq!(first["rate"], "18.000000");
        assert_eq!(first["lines"], json!([]));
        assert_eq!(net(first, "money"), 1_044_000, "{}", app.engine);
        assert_eq!(net(first, "accounts_receivable"), -986_000);
        assert_eq!(net(first, "fx_gain"), -58_000);
        assert_eq!(net(first, "fx_loss"), 0);
        assert_eq!(net(first, "vat_output_pending"), 136_000);
        assert_eq!(net(first, "vat_output_collected"), -136_000);
        assert_eq!(first["settlements"].as_array().unwrap().len(), 1);
        assert_eq!(first["settlements"][0]["open_item_id"], item_id);
        assert_eq!(first["settlements"][0]["amount"], 58_000);
        assert_eq!(first["settlements"][0]["carrying_base"], 986_000);
        assert_eq!(first["settlements"][0]["paid_base"], 1_044_000);
        assert_eq!(first["settlements"][0]["vat_base"], 136_000);
        assert_eq!(first["movements"].as_array().unwrap().len(), 1);
        assert_eq!(first["movements"][0]["money_account_id"], bank);
        assert_eq!(first["movements"][0]["amount"], 58_000);
        assert_eq!(first["movements"][0]["amount_base"], 1_044_000);
        let after_first = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(after_first["outstanding"], 58_000, "{}", app.engine);
        assert_eq!(after_first["outstanding_base"], 986_000);
        assert_eq!(after_first["vat_pending_base"], 136_000);
        assert_eq!(after_first["active"], true);

        let body = settlement(&bank, 58_000, Some("16.5"), &[(item_id, 58_000)]);
        let second = created(&app, "/collections", &token, "operation", &body).await;
        assert_eq!(second["rate"], "16.500000");
        assert_eq!(net(&second, "money"), 957_000, "{}", app.engine);
        assert_eq!(net(&second, "accounts_receivable"), -986_000);
        assert_eq!(net(&second, "fx_gain"), 0);
        assert_eq!(net(&second, "fx_loss"), 29_000);
        assert_eq!(net(&second, "vat_output_pending"), 136_000);
        assert_eq!(net(&second, "vat_output_collected"), -136_000);
        assert_eq!(second["settlements"][0]["carrying_base"], 986_000);
        assert_eq!(second["settlements"][0]["paid_base"], 957_000);

        let done = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(done["outstanding"], 0, "{}", app.engine);
        assert_eq!(done["outstanding_base"], 0);
        assert_eq!(done["vat_pending_base"], 0);
        let collected =
            -(net(first, "vat_output_collected") + net(&second, "vat_output_collected"));
        assert_eq!(collected, 272_000);
        for account_name in ["accounts_receivable", "vat_output_pending"] {
            let total =
                net(&sale, account_name) + net(first, account_name) + net(&second, account_name);
            assert_eq!(total, 0, "{} {account_name}", app.engine);
        }
        assert_eq!(balance(&app, &token, &bank).await, (116_000, 2_001_000));
        let (_, collections) = get(&app, "/operations?kind=collection", &token).await;
        assert_eq!(collections["operations"].as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn payment_from_mxn_account_for_usd_payable() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        assert_eq!(
            net(&expense, "accounts_payable"),
            -1_972_000,
            "{}",
            app.engine
        );
        let item = item_of(&app, &token, "payable", &expense).await;
        assert_eq!(item["outstanding_base"], 1_972_000);
        assert_eq!(item["vat_pending_base"], 272_000);

        let body = settlement(&cash, 1_900_000, None, &[(id(&item), 116_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Caja is at -19000.00 MXN",
                "money_account_id": cash,
            }])
        );
        let payment = &response["operation"];
        assert_eq!(payment["kind"], "payment");
        assert_eq!(payment["currency"], "MXN");
        assert_eq!(payment["rate"], Value::Null);
        assert_eq!(payment["lines"], json!([]));
        assert_eq!(net(payment, "money"), -1_900_000, "{}", app.engine);
        assert_eq!(net(payment, "accounts_payable"), 1_972_000);
        assert_eq!(net(payment, "fx_gain"), -72_000);
        assert_eq!(net(payment, "fx_loss"), 0);
        assert_eq!(net(payment, "vat_input_pending"), -272_000);
        assert_eq!(net(payment, "vat_input_paid"), 272_000);
        let row = &payment["settlements"][0];
        assert_eq!(row["amount"], 116_000);
        assert_eq!(row["carrying_base"], 1_972_000);
        assert_eq!(row["paid_base"], 1_900_000);
        assert_eq!(row["vat_base"], 272_000);
        assert_eq!(payment["movements"][0]["amount"], -1_900_000);
        assert_eq!(payment["movements"][0]["amount_base"], -1_900_000);
        let done = item_of(&app, &token, "payable", &expense).await;
        assert_eq!(done["outstanding"], 0);
        assert_eq!(done["outstanding_base"], 0);
        assert_eq!(done["vat_pending_base"], 0);
        assert_eq!(balance(&app, &token, &cash).await, (-1_900_000, -1_900_000));
    }
}

#[tokio::test]
async fn payment_losses_and_partial_payments_in_base_currency() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;
        let body = settlement(&cash, 1_000_000, None, &[(id(&item), 58_000)]);
        let payment = created(&app, "/payments", &token, "operation", &body).await;
        assert_eq!(net(&payment, "money"), -1_000_000, "{}", app.engine);
        assert_eq!(net(&payment, "accounts_payable"), 986_000);
        assert_eq!(net(&payment, "fx_loss"), 14_000);
        assert_eq!(net(&payment, "fx_gain"), 0);
        assert_eq!(net(&payment, "vat_input_paid"), 136_000);
        let left = item_of(&app, &token, "payable", &expense).await;
        assert_eq!(left["outstanding"], 58_000);
        assert_eq!(left["outstanding_base"], 986_000);
        assert_eq!(left["vat_pending_base"], 136_000);
        assert_eq!(left["active"], true);
    }
}

#[tokio::test]
async fn one_collection_for_two_invoices() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let customer = contact(&app, &token, "Cliente SA").await;
        let first = credit_sale(
            &app,
            &token,
            &repair,
            "USD",
            Some("17"),
            10_000,
            Some(&customer),
        )
        .await;
        let second = credit_sale(
            &app,
            &token,
            &repair,
            "USD",
            Some("17"),
            10_000,
            Some(&customer),
        )
        .await;
        let a = item_of(&app, &token, "receivable", &first).await;
        let b = item_of(&app, &token, "receivable", &second).await;
        assert_eq!(a["outstanding_base"], 197_200, "{}", app.engine);

        let body = settlement(&cash, 300_001, None, &[(id(&a), 5_000), (id(&b), 11_600)]);
        let (status, response) = post(&app, "/collections", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["contact_id"], customer);
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        let rows = operation["settlements"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        let row = |item: &Value| {
            rows.iter()
                .find(|row| row["open_item_id"] == item["id"])
                .unwrap()
        };
        assert_eq!(row(&a)["amount"], 5_000);
        assert_eq!(row(&a)["paid_base"], 90_362, "{}", app.engine);
        assert_eq!(row(&a)["carrying_base"], 85_000);
        assert_eq!(row(&a)["vat_base"], 11_724);
        assert_eq!(row(&b)["amount"], 11_600);
        assert_eq!(row(&b)["paid_base"], 209_639, "{}", app.engine);
        assert_eq!(row(&b)["carrying_base"], 197_200);
        assert_eq!(row(&b)["vat_base"], 27_200);
        let paid: i64 = rows.iter().map(|r| r["paid_base"].as_i64().unwrap()).sum();
        assert_eq!(paid, 300_001);
        assert_eq!(net(operation, "money"), 300_001);
        assert_eq!(net(operation, "accounts_receivable"), -282_200);
        assert_eq!(net(operation, "fx_gain"), -17_801);
        assert_eq!(net(operation, "vat_output_collected"), -38_924);
        assert_eq!(operation["movements"].as_array().unwrap().len(), 1);
        assert_eq!(operation["movements"][0]["amount"], 300_001);
        assert_eq!(operation["movements"][0]["amount_base"], 300_001);
        let a_after = item_of(&app, &token, "receivable", &first).await;
        assert_eq!(a_after["outstanding"], 6_600);
        assert_eq!(a_after["outstanding_base"], 112_200);
        assert_eq!(a_after["vat_pending_base"], 15_476);
        let b_after = item_of(&app, &token, "receivable", &second).await;
        assert_eq!(b_after["outstanding"], 0);
        assert_eq!(b_after["outstanding_base"], 0);
        assert_eq!(b_after["vat_pending_base"], 0);
    }
}

#[tokio::test]
async fn contact_is_shared_or_null() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let ana = contact(&app, &token, "Ana").await;
        let beto = contact(&app, &token, "Beto").await;
        let mut items = Vec::new();
        for owner in [Some(&ana), Some(&beto), None] {
            let sale = credit_sale(
                &app,
                &token,
                &repair,
                "MXN",
                None,
                10_000,
                owner.map(String::as_str),
            )
            .await;
            items.push(item_of(&app, &token, "receivable", &sale).await);
        }
        let collect = |picked: &[usize]| {
            let allocations: Vec<(&str, i64)> =
                picked.iter().map(|i| (id(&items[*i]), 100)).collect();
            settlement(&cash, 100 * picked.len() as i64, None, &allocations)
        };
        let alone = created(&app, "/collections", &token, "operation", &collect(&[0])).await;
        assert_eq!(alone["contact_id"], ana, "{}", app.engine);
        let mixed = created(&app, "/collections", &token, "operation", &collect(&[0, 1])).await;
        assert_eq!(mixed["contact_id"], Value::Null, "{}", app.engine);
        let with_none = created(&app, "/collections", &token, "operation", &collect(&[1, 2])).await;
        assert_eq!(with_none["contact_id"], Value::Null);
        let none_only = created(&app, "/collections", &token, "operation", &collect(&[2])).await;
        assert_eq!(none_only["contact_id"], Value::Null);
    }
}

#[tokio::test]
async fn allocation_over_outstanding_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        let sale = credit_sale(&app, &token, &repair, "USD", Some("17"), 100_000, None).await;
        let item = item_of(&app, &token, "receivable", &sale).await;
        let before = snapshot(&app, &token).await;
        let message = "each allocated amount must be positive and at most what is outstanding";
        for amount in [116_001, 0, -5] {
            let body = settlement(&bank, amount.max(1), Some("17"), &[(id(&item), amount)]);
            assert_message(
                &app,
                post(&app, "/collections", &token, &body).await,
                message,
            );
        }
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn wrong_kind_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let sale = credit_sale(&app, &token, &repair, "MXN", None, 10_000, None).await;
        let expense = credit_expense(&app, &token, "MXN", None, 10_000).await;
        let receivable = item_of(&app, &token, "receivable", &sale).await;
        let payable = item_of(&app, &token, "payable", &expense).await;
        let before = snapshot(&app, &token).await;
        let collect_payable = settlement(&cash, 11_600, None, &[(id(&payable), 11_600)]);
        assert_message(
            &app,
            post(&app, "/collections", &token, &collect_payable).await,
            "only receivables can be collected",
        );
        let pay_receivable = settlement(&cash, 11_600, None, &[(id(&receivable), 11_600)]);
        assert_message(
            &app,
            post(&app, "/payments", &token, &pay_receivable).await,
            "only payables can be paid",
        );
        let mixed = settlement(
            &cash,
            23_200,
            None,
            &[(id(&receivable), 11_600), (id(&payable), 11_600)],
        );
        assert_error(
            &app,
            post(&app, "/collections", &token, &mixed).await,
            422,
            "validation_error",
        );
        assert_error(
            &app,
            post(&app, "/payments", &token, &mixed).await,
            422,
            "validation_error",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn account_in_third_currency_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let euros = account(&app, &token, "Bank EUR", "EUR").await;
        let sale = credit_sale(&app, &token, &repair, "USD", Some("17"), 100_000, None).await;
        let item = item_of(&app, &token, "receivable", &sale).await;
        let before = snapshot(&app, &token).await;
        for rate in [None, Some("18")] {
            let body = settlement(&euros, 116_000, rate, &[(id(&item), 116_000)]);
            assert_message(
                &app,
                post(&app, "/collections", &token, &body).await,
                "the money account must be in the document currency or the base currency",
            );
        }
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn settled_item_is_not_open() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let sale = credit_sale(&app, &token, &repair, "MXN", None, 10_000, None).await;
        let item = item_of(&app, &token, "receivable", &sale).await;
        let body = settlement(&cash, 11_600, None, &[(id(&item), 11_600)]);
        created(&app, "/collections", &token, "operation", &body).await;
        let before = snapshot(&app, &token).await;
        assert_message(
            &app,
            post(&app, "/collections", &token, &body).await,
            "open item is not open",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn invalid_requests_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        let retired = account(&app, &token, "Vieja", "MXN").await;
        let (status, _) = patch(
            &app,
            &format!("/money-accounts/{retired}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200, "{}", app.engine);
        let peso = credit_sale(&app, &token, &repair, "MXN", None, 10_000, None).await;
        let dollar = credit_sale(&app, &token, &repair, "USD", Some("17"), 10_000, None).await;
        let peso = item_of(&app, &token, "receivable", &peso).await;
        let dollar = item_of(&app, &token, "receivable", &dollar).await;
        let (peso, dollar) = (id(&peso), id(&dollar));
        let before = snapshot(&app, &token).await;

        let ghosts: Vec<(&str, i64)> = (0..101).map(|_| (GHOST, 1)).collect();
        let with = |key: &str, value: Value| {
            let mut body = settlement(&cash, 11_600, None, &[(peso, 11_600)]);
            body[key] = value;
            body
        };
        let cases = [
            (
                settlement(&cash, 100, None, &[]),
                "a collection needs 1 to 100 allocations",
            ),
            (
                settlement(&cash, 101, None, &ghosts),
                "a collection needs 1 to 100 allocations",
            ),
            (
                with("memo", json!("x".repeat(501))),
                "memo must be at most 500 characters",
            ),
            (
                with("rate", json!("abc")),
                "rate must be a positive decimal number with at most 6 decimals",
            ),
            (
                with("rate", json!("17")),
                "rate must be left out when the currency is the base currency",
            ),
            (
                with("money_account_id", json!(GHOST)),
                "money_account_id does not exist",
            ),
            (
                with("money_account_id", json!(retired)),
                "the money account is inactive",
            ),
            (
                settlement(&cash, 11_600, None, &[(GHOST, 11_600)]),
                "open_item_id does not exist",
            ),
            (
                settlement(&cash, 11_600, None, &[(peso, 5_800), (peso, 5_800)]),
                "each open item may be allocated once",
            ),
            (with("amount", json!(0)), "the amount must be positive"),
            (
                settlement(&bank, 11_599, Some("17"), &[(dollar, 1_160)]),
                "the amount must equal the sum of the allocations",
            ),
            (
                settlement(&bank, 1_160, None, &[(dollar, 1_160)]),
                "rate is required when the currency is not the base currency",
            ),
            (
                settlement(&cash, 11_600, None, &[(peso, 11_600), (dollar, 1_160)]),
                "all open items must be in the same currency",
            ),
        ];
        for (body, message) in cases {
            let response = post(&app, "/collections", &token, &body).await;
            assert_message(&app, response, message);
        }
        let mut unknown = settlement(&cash, 11_600, None, &[(peso, 11_600)]);
        unknown["extra"] = json!(1);
        assert_error(
            &app,
            post(&app, "/collections", &token, &unknown).await,
            422,
            "validation_error",
        );
        let mut no_date = settlement(&cash, 11_600, None, &[(peso, 11_600)]);
        no_date.as_object_mut().unwrap().remove("date");
        assert_error(
            &app,
            post(&app, "/payments", &token, &no_date).await,
            422,
            "validation_error",
        );
        assert_message(
            &app,
            post(
                &app,
                "/payments",
                &token,
                &settlement(&cash, 100, None, &[]),
            )
            .await,
            "a payment needs 1 to 100 allocations",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn viewer_cannot_collect_or_pay() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let repair = service(&app, &owner).await;
        let cash = account(&app, &owner, "Caja", "MXN").await;
        let sale = credit_sale(&app, &owner, &repair, "MXN", None, 10_000, None).await;
        let item = item_of(&app, &owner, "receivable", &sale).await;
        let viewer = app.viewer_token().await;
        let body = settlement(&cash, 5_000, None, &[(id(&item), 5_000)]);
        for path in ["/collections", "/payments"] {
            assert_error(
                &app,
                post(&app, path, &viewer, &body).await,
                403,
                "forbidden",
            );
            assert_error(
                &app,
                post(&app, path, &viewer, &json!({})).await,
                403,
                "forbidden",
            );
        }
        let untouched = item_of(&app, &owner, "receivable", &sale).await;
        assert_eq!(untouched["outstanding"], 11_600, "{}", app.engine);
        let bookkeeper = app.bookkeeper_token().await;
        let (status, response) = post(&app, "/collections", &bookkeeper, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let anonymous = app
            .client
            .post(app.url("/api/v1/collections"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous.status(), 401);
    }
}

#[tokio::test]
async fn paying_a_purchase_leaves_stock_alone() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let purchase = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "4", "unit_price": 2_500, "tax": "exempt" }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &purchase).await;
        let item = item_of(&app, &token, "payable", &bought).await;
        let body = settlement(&cash, 10_000, None, &[(id(&item), 10_000)]);
        let payment = created(&app, "/payments", &token, "operation", &body).await;
        assert_eq!(net(&payment, "money"), -10_000, "{}", app.engine);
        assert_eq!(net(&payment, "accounts_payable"), 10_000);
        assert_eq!(net(&payment, "fx_gain"), 0);
        assert_eq!(net(&payment, "fx_loss"), 0);
        assert_eq!(net(&payment, "inventory"), 0);
        let (_, products) = get(&app, "/products", &token).await;
        assert_eq!(products["products"][0]["on_hand"], "4");
        assert_eq!(products["products"][0]["stock_value_base"], 10_000);
    }
}

#[tokio::test]
async fn concurrent_collections_of_one_item_settle_it_once() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Bank USD", "USD").await;
        let sale = credit_sale(&app, &token, &repair, "USD", Some("17"), 100_000, None).await;
        let item = item_of(&app, &token, "receivable", &sale).await;
        let body = settlement(&bank, 116_000, Some("18"), &[(id(&item), 116_000)]);

        let (first, second) = tokio::join!(
            post(&app, "/collections", &token, &body),
            post(&app, "/collections", &token, &body)
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [201, 422], "{}: {first:?} {second:?}", app.engine);
        let loser = if first.0 == 422 { first } else { second };
        assert_message(&app, loser, "open item is not open");
        let done = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(done["outstanding"], 0, "{}", app.engine);
        assert_eq!(done["outstanding_base"], 0);
        assert_eq!(done["vat_pending_base"], 0);
        assert_eq!(balance(&app, &token, &bank).await, (116_000, 2_088_000));
        let (_, collections) = get(&app, "/operations?kind=collection", &token).await;
        assert_eq!(collections["operations"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn cash_expense_below_zero_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let body = json!({ "date": "2027-02-01", "money_account_id": bank, "amount": 500_000 });
        created(&app, "/owner-contributions", &token, "operation", &body).await;
        let body = json!({
            "date": "2027-02-05",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{ "category_id": rent, "description": "Renta", "subtotal": 1_000_000, "tax": vat16() }],
        });
        let (status, response) = post(&app, "/expenses", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Banco is at -6600.00 MXN",
                "money_account_id": bank,
            }]),
            "{}",
            app.engine
        );
        assert_eq!(balance(&app, &token, &bank).await, (-660_000, -660_000));
    }
}

#[tokio::test]
async fn payment_within_balance_has_no_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let body = json!({ "date": "2027-02-01", "money_account_id": cash, "amount": 116_000 });
        created(&app, "/owner-contributions", &token, "operation", &body).await;
        let expense = credit_expense(&app, &token, "MXN", None, 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;
        let body = settlement(&cash, 116_000, None, &[(id(&item), 116_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
        assert_eq!(balance(&app, &token, &cash).await, (0, 0));
    }
}

const BEFORE_DOCUMENT: &str = "date must not be before the date of the document it settles";

fn assert_before_document(app: &TestApp, (status, body): (u16, Value)) {
    assert_eq!(status, 422, "{}: {body}", app.engine);
    assert_eq!(body["code"], "before_source_date", "{}", app.engine);
    assert_eq!(body["message"], BEFORE_DOCUMENT, "{}", app.engine);
}

async fn credit_sale_on(app: &TestApp, token: &str, service_id: &str, date: &str) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": service_id, "quantity": "1", "unit_price": 100_000, "tax": vat16() }],
    });
    created(app, "/sales", token, "operation", &body).await
}

fn dated(mut body: Value, date: &str) -> Value {
    body["date"] = json!(date);
    body
}

#[tokio::test]
async fn collection_before_invoice_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let sale = credit_sale_on(&app, &token, &repair, "2027-02-10").await;
        let item = item_of(&app, &token, "receivable", &sale).await;
        let body = settlement(&bank, 116_000, None, &[(id(&item), 116_000)]);

        let before = snapshot(&app, &token).await;
        let early = dated(body.clone(), "2027-02-09");
        assert_before_document(&app, post(&app, "/collections", &token, &early).await);
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = dated(body, "2027-02-10");
        let (status, response) = post(&app, "/collections", &token, &same_day).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["operation"]["date"], "2027-02-10");
        let settled = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(settled["outstanding"], 0, "{}", app.engine);
    }
}

#[tokio::test]
async fn payment_before_purchase_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let purchase = json!({
            "date": "2027-02-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "4", "unit_price": 2_500, "tax": "exempt" }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &purchase).await;
        let item = item_of(&app, &token, "payable", &bought).await;
        let body = settlement(&bank, 10_000, None, &[(id(&item), 10_000)]);

        let before = snapshot(&app, &token).await;
        let early = dated(body.clone(), "2027-02-09");
        assert_before_document(&app, post(&app, "/payments", &token, &early).await);
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let same_day = dated(body, "2027-02-10");
        let (status, response) = post(&app, "/payments", &token, &same_day).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["operation"]["date"], "2027-02-10");
        let settled = item_of(&app, &token, "payable", &bought).await;
        assert_eq!(settled["outstanding"], 0, "{}", app.engine);
    }
}

#[tokio::test]
async fn collection_is_checked_against_every_invoice_it_settles() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let first = credit_sale_on(&app, &token, &repair, "2027-02-10").await;
        let second = credit_sale_on(&app, &token, &repair, "2027-02-12").await;
        let a = item_of(&app, &token, "receivable", &first).await;
        let b = item_of(&app, &token, "receivable", &second).await;
        let both = settlement(
            &bank,
            232_000,
            None,
            &[(id(&a), 116_000), (id(&b), 116_000)],
        );

        let before = snapshot(&app, &token).await;
        let early = dated(both.clone(), "2027-02-11");
        assert_before_document(&app, post(&app, "/collections", &token, &early).await);
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);

        let only_first = dated(
            settlement(&bank, 116_000, None, &[(id(&a), 116_000)]),
            "2027-02-11",
        );
        let (status, response) = post(&app, "/collections", &token, &only_first).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);

        let late = dated(
            settlement(&bank, 116_000, None, &[(id(&b), 116_000)]),
            "2027-02-12",
        );
        let (status, response) = post(&app, "/collections", &token, &late).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
    }
}

const TYPO_WARNING: &str = "the rate 1.700000 differs 90.00% from the last recorded rate 17.000000";

async fn fund(app: &TestApp, token: &str, account_id: &str, amount: i64, rate: Option<&str>) {
    let mut body =
        json!({ "date": "2027-02-01", "money_account_id": account_id, "amount": amount });
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    created(app, "/owner-contributions", token, "operation", &body).await;
}

fn rate_deviation(message: &str) -> Value {
    json!([{ "code": "rate_deviation", "message": message }])
}

#[tokio::test]
async fn typo_rate_payment_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        fund(&app, &token, &cash, 1_000_000, None).await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;

        let body = settlement(&cash, 170_000, None, &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
        assert_eq!(response["operation"]["kind"], "payment");
        assert_eq!(balance(&app, &token, &cash).await, (830_000, 830_000));
        let left = item_of(&app, &token, "payable", &expense).await;
        assert_eq!(left["outstanding"], 16_000, "{}", app.engine);
    }
}

#[tokio::test]
async fn typo_rate_collection_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let sale = credit_sale(&app, &token, &repair, "USD", Some("17"), 100_000, None).await;
        let item = item_of(&app, &token, "receivable", &sale).await;

        let body = settlement(&bank, 170_000, None, &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/collections", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
        assert_eq!(response["operation"]["kind"], "collection");
    }
}

#[tokio::test]
async fn normal_payment_has_no_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        fund(&app, &token, &cash, 2_000_000, None).await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;

        let body = settlement(&cash, 1_750_000, None, &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}

#[tokio::test]
async fn reference_is_latest_recorded_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        fund(&app, &token, &cash, 3_000_000, None).await;
        let first = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        credit_expense_on(&app, &token, "USD", Some("20"), 100_000, "2027-02-05").await;
        let item = item_of(&app, &token, "payable", &first).await;

        let body = settlement(&cash, 1_980_000, None, &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}

#[tokio::test]
async fn rates_dated_after_the_payment_are_not_the_reference() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        fund(&app, &token, &cash, 3_000_000, None).await;
        let first = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        credit_expense_on(&app, &token, "USD", Some("20"), 100_000, "2027-02-15").await;
        let item = item_of(&app, &token, "payable", &first).await;

        let body = settlement(&cash, 1_980_000, None, &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(
                "the rate 19.800000 differs 16.47% from the last recorded rate 17.000000"
            ),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn foreign_account_typo_rate_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        fund(&app, &token, &dollars, 200_000, Some("17")).await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;

        let body = settlement(&dollars, 100_000, Some("1.7"), &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
        assert_eq!(response["operation"]["rate"], "1.700000");
    }
}

#[tokio::test]
async fn foreign_account_normal_rate_has_no_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        fund(&app, &token, &dollars, 200_000, Some("17")).await;
        let expense = credit_expense(&app, &token, "USD", Some("17"), 100_000).await;
        let item = item_of(&app, &token, "payable", &expense).await;

        let body = settlement(&dollars, 100_000, Some("17.3"), &[(id(&item), 100_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}

#[tokio::test]
async fn returns_do_not_become_the_reference_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        fund(&app, &token, &cash, 3_000_000, None).await;
        let cable = product(&app, &token, "Cable", false).await;
        let body = json!({
            "date": "2027-02-01",
            "currency": "USD",
            "rate": "17",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "10", "unit_price": 10_000, "tax": "exempt" }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &body).await;
        credit_expense_on(&app, &token, "USD", Some("20"), 100_000, "2027-02-05").await;
        let body = json!({
            "date": "2027-02-08",
            "purchase_id": bought["id"],
            "lines": [{ "source_line_no": 0, "quantity": "1" }],
        });
        let returned = created(&app, "/supplier-returns", &token, "operation", &body).await;
        assert_eq!(returned["rate"], "17.000000", "{}", app.engine);
        let item = item_of(&app, &token, "payable", &bought).await;

        let body = settlement(&cash, 990_000, None, &[(id(&item), 50_000)]);
        let (status, response) = post(&app, "/payments", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}

#[tokio::test]
async fn payment_before_invoice_is_before_source_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let purchase = json!({
            "date": "2027-02-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "1", "unit_price": 10_000, "tax": "exempt" }],
        });
        let bought = created(&app, "/purchases", &token, "operation", &purchase).await;
        let item = item_of(&app, &token, "payable", &bought).await;
        let body = settlement(&bank, 10_000, None, &[(id(&item), 10_000)]);
        let early = dated(body, "2027-02-09");
        let response = post(&app, "/payments", &token, &early).await;
        assert!(response.1.get("details").is_none(), "{}", app.engine);
        assert_before_document(&app, response);
    }
}

#[tokio::test]
async fn open_items_have_document_date() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        for (path, date) in [("/purchases", "2027-01-10"), ("/sales", "2027-01-15")] {
            let body = json!({
                "date": date,
                "currency": "MXN",
                "payment": { "type": "credit", "due_date": "2027-02-10" },
                "lines": [{ "product_id": cable, "quantity": "1", "unit_price": 50000, "tax": vat16() }],
            });
            created(&app, path, &token, "operation", &body).await;
        }
        let payables = open_items(&app, &token, "payable").await;
        assert_eq!(payables.len(), 1, "{}", app.engine);
        assert_eq!(payables[0]["document_date"], "2027-01-10", "{}", app.engine);
        assert_eq!(payables[0]["due_date"], "2027-02-10");
        let receivables = open_items(&app, &token, "receivable").await;
        assert_eq!(receivables.len(), 1, "{}", app.engine);
        assert_eq!(
            receivables[0]["document_date"], "2027-01-15",
            "{}",
            app.engine
        );
    }
}
