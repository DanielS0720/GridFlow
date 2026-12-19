use serde_json::{Value, json};

use super::{TestApp, account, category_id, created, get, patch, post, vat16};

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn named(app: &TestApp, token: &str, path: &str, key: &str, body: Value) -> String {
    id(&created(app, path, token, key, &body).await)
}

async fn open_item(app: &TestApp, token: &str, kind: &str, operation: &Value) -> String {
    let (status, body) = get(app, &format!("/open-items?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let found = body["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap();
    id(found)
}

async fn put_svg_logo(app: &TestApp, token: &str) {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#1565C0"/></svg>"##;
    let response = app
        .client
        .put(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(token)
        .header("content-type", "image/svg+xml")
        .body(svg.as_bytes().to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204, "{}", app.engine);
}

pub async fn quarter_scenario(app: &TestApp, token: &str) {
    let (status, settings) = patch(
        app,
        "/settings",
        token,
        &json!({ "fiscal_year_start_month": 1, "tax_regime": { "regime": "resico_pf" } }),
    )
    .await;
    assert_eq!(status, 200, "{}: {settings}", app.engine);
    put_svg_logo(app, token).await;

    let goods = category_id(app, token, "revenue", "Ventas").await;
    let services = category_id(app, token, "revenue", "Servicios").await;
    let rent = category_id(app, token, "operating_expenses", "Renta").await;
    let laptop = named(
        app,
        token,
        "/products",
        "product",
        json!({
            "name": "Laptop", "kind": "resale", "unit": "pza", "serial_tracked": true,
            "revenue_category_id": goods,
        }),
    )
    .await;
    let cable = named(
        app,
        token,
        "/products",
        "product",
        json!({ "name": "Cable", "kind": "resale", "unit": "m", "revenue_category_id": goods }),
    )
    .await;
    let repair = named(
        app,
        token,
        "/products",
        "product",
        json!({
            "name": "Repair", "kind": "service", "unit": "hr", "revenue_category_id": services,
        }),
    )
    .await;
    let customer = named(
        app,
        token,
        "/contacts",
        "contact",
        json!({ "name": "Constructora Norte", "kind": "customer" }),
    )
    .await;
    let supplier = named(
        app,
        token,
        "/contacts",
        "contact",
        json!({ "name": "Cables USA", "kind": "supplier" }),
    )
    .await;
    let bank = account(app, token, "Banco", "MXN").await;
    let cash = named(
        app,
        token,
        "/money-accounts",
        "money_account",
        json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
    )
    .await;

    created(
        app,
        "/opening",
        token,
        "operation",
        &json!({
            "date": "2026-12-31",
            "money": [
                { "money_account_id": bank, "amount": 100_000 },
                { "money_account_id": cash, "amount": 500_000 },
            ],
            "inventory": [
                {
                    "product_id": laptop, "quantity": "1", "cost_base": 1_500_000,
                    "serials": [{ "serial": "LT-1", "cost_base": 1_500_000 }],
                },
                { "product_id": cable, "quantity": "100", "cost_base": 100_000 },
            ],
            "receivables": [{
                "contact_id": customer, "currency": "MXN", "amount": 116_000,
                "vat_pending_base": 16_000, "due_date": "2027-01-31",
            }],
        }),
    )
    .await;
    created(
        app,
        "/fixed-assets",
        token,
        "operation",
        &json!({
            "date": "2027-01-08",
            "contact_id": supplier,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "name": "Office computer",
            "category": "computer",
            "subtotal": 1_200_000,
            "tax": vat16(),
            "in_service_date": "2027-01-08",
        }),
    )
    .await;
    let usd_purchase = created(
        app,
        "/purchases",
        token,
        "operation",
        &json!({
            "date": "2027-01-10",
            "contact_id": supplier,
            "currency": "USD",
            "rate": "17.5",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "100", "unit_price": 100, "tax": vat16() }],
        }),
    )
    .await;
    created(
        app,
        "/sales",
        token,
        "operation",
        &json!({
            "date": "2027-01-15",
            "contact_id": customer,
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{ "product_id": cable, "quantity": "50", "unit_price": 2_000, "tax": vat16() }],
        }),
    )
    .await;
    let service_sale = created(
        app,
        "/sales",
        token,
        "operation",
        &json!({
            "date": "2027-01-20",
            "contact_id": customer,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": repair, "quantity": "1", "unit_price": 300_000, "tax": vat16() }],
        }),
    )
    .await;
    let payable = open_item(app, token, "payable", &usd_purchase).await;
    let (status, payment) = post(
        app,
        "/payments",
        token,
        &json!({
            "date": "2027-02-05",
            "money_account_id": bank,
            "amount": 20_300,
            "allocations": [{ "open_item_id": payable, "amount": 11_600 }],
        }),
    )
    .await;
    assert_eq!(status, 201, "{}: {payment}", app.engine);
    let laptop_sale = created(
        app,
        "/sales",
        token,
        "operation",
        &json!({
            "date": "2027-02-10",
            "contact_id": customer,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": laptop, "quantity": "1", "unit_price": 2_500_000,
                "tax": vat16(), "serials": ["LT-1"],
            }],
        }),
    )
    .await;
    let receivable = open_item(app, token, "receivable", &laptop_sale).await;
    created(
        app,
        "/collections",
        token,
        "operation",
        &json!({
            "date": "2027-02-20",
            "money_account_id": cash,
            "amount": 1_160_000,
            "allocations": [{ "open_item_id": receivable, "amount": 1_160_000 }],
        }),
    )
    .await;
    let march_sale = created(
        app,
        "/sales",
        token,
        "operation",
        &json!({
            "date": "2027-03-05",
            "contact_id": customer,
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{ "product_id": cable, "quantity": "100", "unit_price": 2_000, "tax": vat16() }],
        }),
    )
    .await;
    created(
        app,
        "/sales",
        token,
        "operation",
        &json!({
            "date": "2027-03-12",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{ "product_id": repair, "quantity": "1", "unit_price": 100_000, "tax": vat16() }],
        }),
    )
    .await;
    created(
        app,
        "/customer-returns",
        token,
        "operation",
        &json!({
            "date": "2027-03-15",
            "sale_id": march_sale["id"],
            "refund_account_id": bank,
            "lines": [{ "source_line_no": 0, "quantity": "10" }],
        }),
    )
    .await;
    created(
        app,
        "/inventory-adjustments",
        token,
        "operation",
        &json!({
            "date": "2027-03-20",
            "lines": [{
                "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "5",
            }],
        }),
    )
    .await;
    let (status, expense) = post(
        app,
        "/expenses",
        token,
        &json!({
            "date": "2027-03-25",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{
                "category_id": rent, "description": "March rent",
                "subtotal": 500_000, "tax": vat16(),
            }],
        }),
    )
    .await;
    assert_eq!(status, 201, "{}: {expense}", app.engine);
    let restock = created(
        app,
        "/purchases",
        token,
        "operation",
        &json!({
            "date": "2027-03-26",
            "contact_id": supplier,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "10", "unit_price": 1_000, "tax": vat16() }],
        }),
    )
    .await;
    created(
        app,
        "/purchase-discounts",
        token,
        "operation",
        &json!({
            "date": "2027-03-28",
            "operation_id": restock["id"],
            "lines": [{ "source_line_no": 0, "subtotal": 500 }],
        }),
    )
    .await;
    let (status, closed) = post(
        app,
        "/periods/close",
        token,
        &json!({ "through": "2027-01-31" }),
    )
    .await;
    assert_eq!(status, 200, "{}: {closed}", app.engine);
    let (status, cancelled) = post(
        app,
        &format!("/operations/{}/cancel", id(&service_sale)),
        token,
        &json!({ "date": "2027-02-15" }),
    )
    .await;
    assert_eq!(status, 201, "{}: {cancelled}", app.engine);
}
