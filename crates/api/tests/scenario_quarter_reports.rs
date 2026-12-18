mod common;

use std::time::Instant;

use chrono::{Days, NaiveDate};
use common::{
    TestApp, account, assert_error, category_id, created, engines_at, get, patch, post, vat16,
};
use gridflow_core::{AccountRef, SystemAccount, resico_month};
use serde_json::{Value, json};
use uuid::Uuid;

const QUARTER: &str = "period=quarter&year=2027&quarter=1";
const MARCH: &str = "period=month&year=2027&month=3";
const JANUARY: &str = "period=month&year=2027&month=1";
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const TYPO_WARNING: &str = "the rate 1.750000 differs 90.00% from the last recorded rate 17.500000";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn named(app: &TestApp, token: &str, path: &str, key: &str, body: Value) -> String {
    id(&created(app, path, token, key, &body).await)
}

async fn report(app: &TestApp, token: &str, name: &str, query: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/{name}?{query}"), token).await;
    assert_eq!(status, 200, "{} {name} {query}: {body}", app.engine);
    body
}

async fn download(app: &TestApp, token: &str, path: &str) -> (String, String, Vec<u8>) {
    let response = app
        .client
        .get(app.url(&format!("/api/v1/reports/{path}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{} {path}", app.engine);
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .map(|value| value.to_str().unwrap().to_owned())
            .unwrap_or_default()
    };
    let content_type = header("content-type");
    let disposition = header("content-disposition");
    (
        content_type,
        disposition,
        response.bytes().await.unwrap().to_vec(),
    )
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

async fn balance(app: &TestApp, account: &AccountRef, on: &str) -> i64 {
    app.store().account_balance(account, day(on)).await.unwrap()
}

async fn system(app: &TestApp, account: SystemAccount, on: &str) -> i64 {
    balance(app, &AccountRef::System(account), on).await
}

async fn money(app: &TestApp, account_id: &str, on: &str) -> i64 {
    let account = AccountRef::Money(Uuid::parse_str(account_id).unwrap());
    balance(app, &account, on).await
}

async fn flow(app: &TestApp, accounts: &[SystemAccount], from: &str, to: &str) -> i64 {
    let before = day(from).checked_sub_days(Days::new(1)).unwrap();
    let mut total = 0;
    for account in accounts {
        let account = AccountRef::System(*account);
        total += app
            .store()
            .account_balance(&account, day(to))
            .await
            .unwrap()
            - app.store().account_balance(&account, before).await.unwrap();
    }
    total
}

fn find<'a>(rows: &'a Value, field: &str, value: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row[field] == value)
        .unwrap()
}

async fn statement_matches_ledger(app: &TestApp, token: &str, query: &str, from: &str, to: &str) {
    let body = report(app, token, "income-statement", query).await;
    assert_eq!(body["period"]["from"], from, "{}", app.engine);
    assert_eq!(body["period"]["to"], to, "{}", app.engine);
    let s = &body["statement"];
    let check = |section: &str, expected: i64| {
        assert_eq!(
            s[section]["total"], expected,
            "{} {query} {section}",
            app.engine
        );
    };
    use SystemAccount::*;
    check("revenue", -flow(app, &[Revenue], from, to).await);
    check(
        "cost_of_sales",
        flow(app, &[CostOfSales, Shrinkage], from, to).await,
    );
    check(
        "operating_expenses",
        flow(app, &[OperatingExpenses, Depreciation], from, to).await
            + s["unposted_depreciation"].as_i64().unwrap(),
    );
    check(
        "other_income",
        -flow(app, &[OtherIncome, FxGain], from, to).await,
    );
    check(
        "other_expenses",
        flow(app, &[OtherExpenses, FxLoss], from, to).await,
    );
    check(
        "income_tax_recorded",
        flow(app, &[IncomeTax], from, to).await,
    );
    assert_eq!(
        s["net_profit"].as_i64().unwrap(),
        s["profit_before_tax"].as_i64().unwrap() - s["isr_estimate"]["amount"].as_i64().unwrap(),
        "{} {query}",
        app.engine
    );

    let sales = report(app, token, "sales", query).await;
    assert_eq!(
        sales["totals"]["revenue"], s["revenue"]["total"],
        "{} {query}",
        app.engine
    );
    assert_eq!(
        sales["totals"]["cost"],
        flow(app, &[CostOfSales], from, to).await,
        "{} {query}",
        app.engine
    );

    let vat = report(app, token, "vat", query).await;
    assert_eq!(
        vat["output_collected"],
        -flow(app, &[VatOutputCollected], from, to).await,
        "{} {query}",
        app.engine
    );
    assert_eq!(
        vat["input_paid"],
        flow(app, &[VatInputPaid], from, to).await,
        "{} {query}",
        app.engine
    );
    assert_eq!(
        vat["output_pending"],
        -system(app, VatOutputPending, to).await,
        "{} {query}",
        app.engine
    );
    assert_eq!(
        vat["input_pending"],
        system(app, VatInputPending, to).await,
        "{} {query}",
        app.engine
    );
}

async fn balances_match_ledger(app: &TestApp, token: &str, query: &str, accounts: &[&str]) {
    let on = "2027-03-31";
    let inventory = report(app, token, "inventory", query).await;
    assert_eq!(inventory["as_of"], on, "{} {query}", app.engine);
    assert_eq!(
        inventory["total_value"],
        system(app, SystemAccount::Inventory, on).await,
        "{} {query}",
        app.engine
    );
    let receivables = report(app, token, "receivables", query).await;
    assert_eq!(receivables["total"], 1_856_000, "{} {query}", app.engine);
    assert_eq!(
        receivables["total"],
        system(app, SystemAccount::AccountsReceivable, on).await,
        "{} {query}",
        app.engine
    );
    let payables = report(app, token, "payables", query).await;
    assert_eq!(payables["total"], 1_392_000, "{} {query}", app.engine);
    assert_eq!(
        payables["total"],
        -system(app, SystemAccount::AccountsPayable, on).await,
        "{} {query}",
        app.engine
    );
    let report = report(app, token, "money-accounts", query).await;
    for (account_id, expected) in accounts.iter().zip([-59_500, 1_660_000]) {
        let row = find(&report["accounts"], "id", account_id);
        assert_eq!(row["closing_base"], expected, "{} {query}", app.engine);
        assert_eq!(
            row["closing_base"],
            money(app, account_id, on).await,
            "{} {query}",
            app.engine
        );
    }
}

#[tokio::test]
async fn quarter_reports_agree_with_the_ledger() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let (status, settings) = patch(
            &app,
            "/settings",
            &token,
            &json!({ "fiscal_year_start_month": 1, "tax_regime": { "regime": "resico_pf" } }),
        )
        .await;
        assert_eq!(status, 200, "{}: {settings}", app.engine);

        let goods = category_id(&app, &token, "revenue", "Ventas").await;
        let services = category_id(&app, &token, "revenue", "Servicios").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let laptop = named(
            &app,
            &token,
            "/products",
            "product",
            json!({
                "name": "Laptop", "kind": "resale", "unit": "pza", "serial_tracked": true,
                "revenue_category_id": goods,
            }),
        )
        .await;
        let cable = named(
            &app,
            &token,
            "/products",
            "product",
            json!({
                "name": "Cable", "kind": "resale", "unit": "m", "revenue_category_id": goods,
            }),
        )
        .await;
        let repair = named(
            &app,
            &token,
            "/products",
            "product",
            json!({
                "name": "Repair", "kind": "service", "unit": "hr",
                "revenue_category_id": services,
            }),
        )
        .await;
        let customer = named(
            &app,
            &token,
            "/contacts",
            "contact",
            json!({ "name": "Constructora Norte", "kind": "customer" }),
        )
        .await;
        let supplier = named(
            &app,
            &token,
            "/contacts",
            "contact",
            json!({ "name": "Cables USA", "kind": "supplier" }),
        )
        .await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let cash = named(
            &app,
            &token,
            "/money-accounts",
            "money_account",
            json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
        )
        .await;

        created(
            &app,
            "/opening",
            &token,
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

        let asset = created(
            &app,
            "/fixed-assets",
            &token,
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
        assert_eq!(asset["kind"], "asset_purchase", "{}", app.engine);

        let usd_purchase = created(
            &app,
            "/purchases",
            &token,
            "operation",
            &json!({
                "date": "2027-01-10",
                "contact_id": supplier,
                "currency": "USD",
                "rate": "17.5",
                "payment": { "type": "credit" },
                "lines": [{
                    "product_id": cable, "quantity": "100", "unit_price": 100, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_eq!(usd_purchase["lines"][0]["total"], 11_600, "{}", app.engine);
        assert_eq!(
            usd_purchase["lines"][0]["subtotal_base"], 175_000,
            "{}",
            app.engine
        );

        let cable_sale = created(
            &app,
            "/sales",
            &token,
            "operation",
            &json!({
                "date": "2027-01-15",
                "contact_id": customer,
                "currency": "MXN",
                "payment": { "type": "cash", "money_account_id": bank },
                "lines": [{
                    "product_id": cable, "quantity": "50", "unit_price": 2_000, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_eq!(
            cable_sale["lines"][0]["cost_base"], 50_000,
            "{}",
            app.engine
        );

        let service_sale = created(
            &app,
            "/sales",
            &token,
            "operation",
            &json!({
                "date": "2027-01-20",
                "contact_id": customer,
                "currency": "MXN",
                "payment": { "type": "credit" },
                "lines": [{
                    "product_id": repair, "quantity": "1", "unit_price": 300_000, "tax": vat16(),
                }],
            }),
        )
        .await;

        let backdated = json!({
            "date": "2027-01-05",
            "contact_id": customer,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "product_id": cable, "quantity": "150", "unit_price": 2_000, "tax": vat16(),
            }],
        });
        assert_error(
            &app,
            post(&app, "/sales", &token, &backdated).await,
            409,
            "insufficient_stock_at_date",
        );

        let payable = open_item(&app, &token, "payable", &usd_purchase).await;
        let (status, payment) = post(
            &app,
            "/payments",
            &token,
            &json!({
                "date": "2027-02-05",
                "money_account_id": bank,
                "amount": 20_300,
                "allocations": [{ "open_item_id": payable, "amount": 11_600 }],
            }),
        )
        .await;
        assert_eq!(status, 201, "{}: {payment}", app.engine);
        assert_eq!(
            payment["warnings"],
            json!([{ "code": "rate_deviation", "message": TYPO_WARNING }]),
            "{}",
            app.engine
        );

        let laptop_sale = created(
            &app,
            "/sales",
            &token,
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
        assert_eq!(
            laptop_sale["lines"][0]["cost_base"], 1_500_000,
            "{}",
            app.engine
        );
        let receivable = open_item(&app, &token, "receivable", &laptop_sale).await;
        created(
            &app,
            "/collections",
            &token,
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
            &app,
            "/sales",
            &token,
            "operation",
            &json!({
                "date": "2027-03-05",
                "contact_id": customer,
                "currency": "MXN",
                "payment": { "type": "cash", "money_account_id": bank },
                "lines": [{
                    "product_id": cable, "quantity": "100", "unit_price": 2_000, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_eq!(
            march_sale["lines"][0]["cost_base"], 137_500,
            "{}",
            app.engine
        );
        created(
            &app,
            "/sales",
            &token,
            "operation",
            &json!({
                "date": "2027-03-12",
                "currency": "MXN",
                "payment": { "type": "cash", "money_account_id": bank },
                "lines": [{
                    "product_id": repair, "quantity": "1", "unit_price": 100_000, "tax": vat16(),
                }],
            }),
        )
        .await;

        let returned = created(
            &app,
            "/customer-returns",
            &token,
            "operation",
            &json!({
                "date": "2027-03-15",
                "sale_id": march_sale["id"],
                "refund_account_id": bank,
                "lines": [{ "source_line_no": 0, "quantity": "10" }],
            }),
        )
        .await;
        assert_eq!(returned["lines"][0]["total"], 23_200, "{}", app.engine);
        let shrinkage = created(
            &app,
            "/inventory-adjustments",
            &token,
            "operation",
            &json!({
                "date": "2027-03-20",
                "lines": [{
                    "product_id": cable, "kind": "shrinkage", "direction": "out",
                    "quantity": "5",
                }],
            }),
        )
        .await;
        assert_eq!(shrinkage["kind"], "inventory_adjustment", "{}", app.engine);

        let (status, rent_expense) = post(
            &app,
            "/expenses",
            &token,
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
        assert_eq!(status, 201, "{}: {rent_expense}", app.engine);
        let warnings = rent_expense["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{}: {rent_expense}", app.engine);
        assert_eq!(warnings[0]["code"], "negative_balance", "{}", app.engine);
        assert_eq!(
            warnings[0]["money_account_id"],
            bank.as_str(),
            "{}",
            app.engine
        );

        let (status, closed) = post(
            &app,
            "/periods/close",
            &token,
            &json!({ "through": "2027-01-31" }),
        )
        .await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        assert_eq!(closed["closed_through"], "2027-01-31", "{}", app.engine);

        let mut january_before = Vec::new();
        for name in ["income-statement", "sales", "vat", "inventory"] {
            january_before.push(report(&app, &token, name, JANUARY).await);
        }
        let (status, cancelled) = post(
            &app,
            &format!("/operations/{}/cancel", id(&service_sale)),
            &token,
            &json!({ "date": "2027-02-15" }),
        )
        .await;
        assert_eq!(status, 201, "{}: {cancelled}", app.engine);
        for (name, before) in ["income-statement", "sales", "vat", "inventory"]
            .iter()
            .zip(&january_before)
        {
            assert_eq!(
                &report(&app, &token, name, JANUARY).await,
                before,
                "{} {name}",
                app.engine
            );
        }
        assert_eq!(
            january_before[0]["statement"]["revenue"]["total"], 400_000,
            "{}",
            app.engine
        );

        statement_matches_ledger(&app, &token, QUARTER, "2027-01-01", "2027-03-31").await;
        statement_matches_ledger(&app, &token, MARCH, "2027-03-01", "2027-03-31").await;
        balances_match_ledger(&app, &token, QUARTER, &[&bank, &cash]).await;
        balances_match_ledger(&app, &token, MARCH, &[&bank, &cash]).await;

        let quarter = report(&app, &token, "income-statement", QUARTER).await;
        let s = &quarter["statement"];
        assert_eq!(s["revenue"]["total"], 2_880_000, "{}", app.engine);
        let lines: Vec<(&str, i64)> = s["revenue"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["label"].as_str().unwrap(), l["amount"].as_i64().unwrap()))
            .collect();
        assert_eq!(
            lines,
            vec![("Ventas", 2_780_000), ("Servicios", 100_000)],
            "{}",
            app.engine
        );
        assert_eq!(s["other_income"]["total"], 182_700, "{}", app.engine);
        assert_eq!(s["unposted_depreciation"], 60_000, "{}", app.engine);
        let march = report(&app, &token, "income-statement", MARCH).await;
        assert_eq!(
            march["statement"]["revenue"]["total"], 280_000,
            "{}",
            app.engine
        );
        assert_eq!(
            march["statement"]["unposted_depreciation"], 30_000,
            "{}",
            app.engine
        );

        let vat = report(&app, &token, "vat", QUARTER).await;
        assert_eq!(vat["output_collected"], 220_800, "{}", app.engine);
        assert_eq!(vat["input_paid"], 108_000, "{}", app.engine);
        assert_eq!(vat["net"], 112_800, "{}", app.engine);
        assert_eq!(vat["net_status"], "payable", "{}", app.engine);
        assert_eq!(vat["output_pending"], 256_000, "{}", app.engine);
        assert_eq!(vat["input_pending"], 192_000, "{}", app.engine);
        let nets: Vec<i64> = vat["months"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["net"].as_i64().unwrap())
            .collect();
        assert_eq!(nets, vec![16_000, 132_000, -35_200], "{}", app.engine);
        let vat_march = report(&app, &token, "vat", MARCH).await;
        assert_eq!(vat_march["output_collected"], 44_800, "{}", app.engine);
        assert_eq!(vat_march["input_paid"], 80_000, "{}", app.engine);
        assert_eq!(vat_march["net"], -35_200, "{}", app.engine);

        let estimate = &s["isr_estimate"];
        assert_eq!(estimate["regime"], "resico_pf", "{}", app.engine);
        assert_eq!(estimate["basis_amount"], 1_380_000, "{}", app.engine);
        let mut monthly = 0;
        for (month, income) in [(1, 100_000), (2, 1_000_000), (3, 280_000)] {
            let body = report(
                &app,
                &token,
                "income-statement",
                &format!("period=month&year=2027&month={month}"),
            )
            .await;
            let month_estimate = &body["statement"]["isr_estimate"];
            assert_eq!(
                month_estimate["basis_amount"], income,
                "{} {month}",
                app.engine
            );
            assert_eq!(
                month_estimate["amount"],
                resico_month(income).0,
                "{}",
                app.engine
            );
            monthly += month_estimate["amount"].as_i64().unwrap();
        }
        assert_eq!(estimate["amount"], monthly, "{}", app.engine);
        assert_eq!(monthly, 13_800, "{}", app.engine);

        let (content_type, _, svg) = download(
            &app,
            &token,
            &format!("income-statement/sankey.svg?{QUARTER}"),
        )
        .await;
        assert!(
            content_type.starts_with("image/svg+xml"),
            "{} {content_type}",
            app.engine
        );
        assert!(
            String::from_utf8(svg).unwrap().starts_with("<svg"),
            "{}",
            app.engine
        );
        let (content_type, _, png) = download(
            &app,
            &token,
            &format!("income-statement/sankey.png?{QUARTER}"),
        )
        .await;
        assert_eq!(content_type, "image/png", "{}", app.engine);
        assert_eq!(png[..8], PNG_SIGNATURE, "{}", app.engine);

        let (lang, stem) = match app.engine {
            "sqlite" => ("es", "paquete-de-reportes"),
            _ => ("en", "report-package"),
        };
        let started = Instant::now();
        let (content_type, disposition, pdf) =
            download(&app, &token, &format!("package/pdf?{QUARTER}&lang={lang}")).await;
        println!(
            "{} package pdf ({lang}): {} ms, {} bytes",
            app.engine,
            started.elapsed().as_millis(),
            pdf.len()
        );
        assert_eq!(content_type, "application/pdf", "{}", app.engine);
        assert!(disposition.contains(stem), "{} {disposition}", app.engine);
        assert!(pdf.starts_with(b"%PDF-"), "{}", app.engine);
    }
}
