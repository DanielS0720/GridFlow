mod common;

use chrono::NaiveDate;
use common::{
    TestApp, account, category_id, created, engines_at, get, patch, post, spawn_app_at, vat16,
};
use serde_json::{Value, json};

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn report(app: &TestApp, token: &str, name: &str, query: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/{name}?{query}"), token).await;
    assert_eq!(status, 200, "{} {name} {query}: {body}", app.engine);
    body
}

async fn product(
    app: &TestApp,
    token: &str,
    name: &str,
    kind: &str,
    revenue_category: Option<&str>,
) -> String {
    let unit = if kind == "service" { "hr" } else { "pza" };
    let mut body = json!({ "name": name, "kind": kind, "unit": unit });
    if let Some(category) = revenue_category {
        body["revenue_category_id"] = json!(category);
    }
    id(&created(app, "/products", token, "product", &body).await)
}

fn line(product: &str, quantity: &str, price: i64) -> Value {
    json!({ "product_id": product, "quantity": quantity, "unit_price": price, "tax": "exempt" })
}

fn taxed(product: &str, quantity: &str, price: i64) -> Value {
    json!({ "product_id": product, "quantity": quantity, "unit_price": price, "tax": vat16() })
}

async fn buy(app: &TestApp, token: &str, date: &str, payment: Value, lines: Value) -> Value {
    let body = json!({ "date": date, "currency": "MXN", "payment": payment, "lines": lines });
    created(app, "/purchases", token, "operation", &body).await
}

async fn sell(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" }, "lines": lines,
    });
    created(app, "/sales", token, "operation", &body).await
}

fn credit() -> Value {
    json!({ "type": "credit" })
}

fn cash(bank: &str) -> Value {
    json!({ "type": "cash", "money_account_id": bank })
}

async fn give_back(app: &TestApp, token: &str, date: &str, sale: &Value, line_no: i32, qty: &str) {
    let body = json!({
        "date": date,
        "sale_id": sale["id"],
        "lines": [{ "source_line_no": line_no, "quantity": qty }],
    });
    created(app, "/customer-returns", token, "operation", &body).await;
}

async fn cancel(app: &TestApp, token: &str, operation: &Value, date: &str) {
    let path = format!("/operations/{}/cancel", id(operation));
    let (status, body) = post(app, &path, token, &json!({ "date": date })).await;
    assert_eq!(status, 201, "{}: {body}", app.engine);
}

async fn close(app: &TestApp, token: &str, through: &str) {
    let (status, body) = post(app, "/periods/close", token, &json!({ "through": through })).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
}

async fn expense(app: &TestApp, token: &str, date: &str, category: &str, subtotal: i64) {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "category_id": category, "description": "Cost", "subtotal": subtotal, "tax": "exempt",
        }],
    });
    created(app, "/expenses", token, "operation", &body).await;
}

async fn open_item(app: &TestApp, token: &str, kind: &str, operation: &Value) -> String {
    let (_, items) = get(app, &format!("/open-items?kind={kind}"), token).await;
    let item = items["open_items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap()
        .clone();
    id(&item)
}

async fn settle(
    app: &TestApp,
    token: &str,
    path: &str,
    date: &str,
    bank: &str,
    item: &str,
    amount: i64,
) {
    let body = json!({
        "date": date,
        "money_account_id": bank,
        "amount": amount,
        "allocations": [{ "open_item_id": item, "amount": amount }],
    });
    created(app, path, token, "operation", &body).await;
}

fn row<'a>(rows: &'a Value, name: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name || r["label"] == name)
        .unwrap_or_else(|| panic!("{name}: {rows}"))
}

fn names(rows: &Value) -> Vec<String> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect()
}

fn level<'a>(body: &'a Value, key: &str) -> &'a Value {
    body["levels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["key"] == key)
        .unwrap()
}

fn month<'a>(body: &'a Value, from: &str) -> &'a Value {
    body["months"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["period"]["from"] == from)
        .unwrap()
}

fn notes(body: &Value) -> Vec<String> {
    body["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn sales_report_equals_income_statement_revenue() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let services = category_id(&app, &token, "revenue", "Servicios").await;
        let cable = product(&app, &token, "Cable", "resale", Some(&sales)).await;
        let repair = product(&app, &token, "Repair", "service", Some(&services)).await;
        buy(
            &app,
            &token,
            "2027-01-05",
            credit(),
            json!([line(&cable, "100", 1_000)]),
        )
        .await;
        let january = sell(
            &app,
            &token,
            "2027-01-15",
            json!([line(&repair, "1", 12_000)]),
        )
        .await;
        close(&app, &token, "2027-01-31").await;
        let january_before = report(&app, &token, "sales", "period=month&year=2027&month=1").await;

        let sale = sell(
            &app,
            &token,
            "2027-03-05",
            json!([line(&cable, "40", 2_500), line(&repair, "2", 10_000)]),
        )
        .await;
        give_back(&app, &token, "2027-03-10", &sale, 0, "10").await;
        let discount = json!({
            "date": "2027-03-12",
            "operation_id": sale["id"],
            "lines": [{ "source_line_no": 1, "subtotal": 5_000 }],
        });
        created(&app, "/sale-discounts", &token, "operation", &discount).await;
        let undone = sell(
            &app,
            &token,
            "2027-03-15",
            json!([line(&cable, "4", 2_500)]),
        )
        .await;
        cancel(&app, &token, &undone, "2027-03-20").await;
        cancel(&app, &token, &january, "2027-03-18").await;

        let query = "period=month&year=2027&month=3";
        let body = report(&app, &token, "sales", query).await;
        let statement = report(&app, &token, "income-statement", query).await;
        assert_eq!(body["period"]["label"], "marzo de 2027", "{}", app.engine);
        assert_eq!(body["currency"], "MXN");
        assert_eq!(body["totals"]["revenue"], 78_000, "{}", app.engine);
        assert_eq!(
            body["totals"]["revenue"],
            statement["statement"]["revenue"]["total"]
        );
        assert_eq!(body["totals"]["cost"], 30_000);
        assert_eq!(
            body["totals"]["cost"],
            statement["statement"]["cost_of_sales"]["total"]
        );
        assert_eq!(body["totals"]["gross_profit"], 48_000);
        assert_eq!(body["totals"]["margin_bp"], 6_154);
        let by_statement: Vec<(String, i64)> = statement["statement"]["revenue"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["label"].as_str().unwrap().to_owned(),
                    l["amount"].as_i64().unwrap(),
                )
            })
            .collect();
        let by_category: Vec<(String, i64)> = body["by_category"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["name"].as_str().unwrap().to_owned(),
                    r["revenue"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(by_category, by_statement, "{}", app.engine);
        assert_eq!(
            by_category,
            vec![
                ("Ventas".to_owned(), 75_000),
                ("Servicios".to_owned(), 3_000)
            ]
        );
        assert_eq!(row(&body["by_category"], "Ventas")["id"], sales.as_str());

        let products = &body["by_product"];
        assert_eq!(names(products), vec!["Cable", "Repair"]);
        let cable_row = row(products, "Cable");
        assert_eq!(cable_row["id"], cable.as_str());
        assert_eq!(cable_row["quantity"], "30", "{}", app.engine);
        assert_eq!(cable_row["revenue"], 75_000);
        assert_eq!(cable_row["cost"], 30_000);
        assert_eq!(cable_row["gross_profit"], 45_000);
        assert_eq!(cable_row["margin_bp"], 6_000);
        let repair_row = row(products, "Repair");
        assert_eq!(repair_row["quantity"], "1");
        assert_eq!(repair_row["revenue"], 3_000);
        assert_eq!(repair_row["cost"], 0);
        assert_eq!(repair_row["margin_bp"], 10_000);
        assert_eq!(
            cable_row["previous"],
            json!({ "amount": 0, "change_bp": null, "trend": "up" })
        );
        assert_eq!(body["previous_period"]["from"], "2027-02-01");
        assert_eq!(body["last_year_period"]["from"], "2026-03-01");

        let january_after = report(&app, &token, "sales", "period=month&year=2027&month=1").await;
        assert_eq!(january_after, january_before, "{}", app.engine);
        assert_eq!(january_after["totals"]["revenue"], 12_000);

        let quarter = report(&app, &token, "sales", "period=quarter&year=2027&quarter=1").await;
        let quarter_statement = report(
            &app,
            &token,
            "income-statement",
            "period=quarter&year=2027&quarter=1",
        )
        .await;
        assert_eq!(quarter["totals"]["revenue"], 90_000);
        assert_eq!(
            quarter["totals"]["revenue"],
            quarter_statement["statement"]["revenue"]["total"]
        );
        assert_eq!(row(&quarter["by_category"], "Servicios")["revenue"], 15_000);
    }
}

#[tokio::test]
async fn sales_by_product_quantities_net_of_returns() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let bolt = product(&app, &token, "Bolt", "resale", Some(&sales)).await;
        let nut = product(&app, &token, "Nut", "resale", None).await;
        buy(
            &app,
            &token,
            "2027-01-05",
            credit(),
            json!([line(&bolt, "20", 50), line(&nut, "10", 80)]),
        )
        .await;
        let february = sell(
            &app,
            &token,
            "2027-02-10",
            json!([line(&bolt, "10", 100), line(&nut, "5", 200)]),
        )
        .await;
        sell(&app, &token, "2027-03-05", json!([line(&bolt, "6", 100)])).await;
        give_back(&app, &token, "2027-03-08", &february, 0, "4").await;
        give_back(&app, &token, "2027-03-09", &february, 1, "2").await;

        let body = report(&app, &token, "sales", "period=month&year=2027&month=3").await;
        let products = &body["by_product"];
        assert_eq!(names(products), vec!["Bolt", "Nut"], "{}", app.engine);
        let bolt_row = row(products, "Bolt");
        assert_eq!(bolt_row["quantity"], "2", "{}", app.engine);
        assert_eq!(bolt_row["revenue"], 200);
        assert_eq!(bolt_row["cost"], 100);
        assert_eq!(bolt_row["gross_profit"], 100);
        assert_eq!(bolt_row["margin_bp"], 5_000);
        assert_eq!(
            bolt_row["previous"],
            json!({ "amount": 1_000, "change_bp": -8_000, "trend": "down" })
        );
        let nut_row = row(products, "Nut");
        assert_eq!(nut_row["quantity"], "-2");
        assert_eq!(nut_row["revenue"], -400);
        assert_eq!(nut_row["cost"], -160);
        assert_eq!(nut_row["gross_profit"], -240);
        assert_eq!(nut_row["margin_bp"], Value::Null);
        assert_eq!(nut_row["previous"]["amount"], 1_000);
        assert_eq!(nut_row["last_year"]["amount"], 0);
        let uncategorized = row(&body["by_category"], "Sin categoría");
        assert_eq!(uncategorized["id"], Value::Null);
        assert_eq!(uncategorized["revenue"], -400);
        assert_eq!(uncategorized["quantity"], "-2");
        assert_eq!(row(&body["by_category"], "Ventas")["quantity"], "2");
        assert_eq!(body["totals"]["revenue"], -200);
        assert_eq!(body["totals"]["margin_bp"], Value::Null);
        assert_eq!(body["totals"]["previous"]["amount"], 2_000);

        let april = report(
            &app,
            &token,
            "sales",
            "period=month&year=2027&month=4&compare=none",
        )
        .await;
        assert_eq!(april["by_product"], json!([]), "{}", app.engine);
        assert_eq!(april["totals"]["revenue"], 0);
        assert_eq!(april["totals"]["previous"], Value::Null);
        assert_eq!(april["previous_period"], Value::Null);

        let english = report(
            &app,
            &token,
            "sales",
            "period=month&year=2027&month=3&lang=en",
        )
        .await;
        assert_eq!(
            row(&english["by_category"], "Uncategorized")["revenue"],
            -400
        );
    }
}

#[tokio::test]
async fn expenses_shares_add_to_10000_bp() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let ads = category_id(&app, &token, "operating_expenses", "Publicidad").await;
        let office = category_id(&app, &token, "operating_expenses", "Papelería y oficina").await;
        let wages = category_id(&app, &token, "operating_expenses", "Sueldos").await;
        let interest = category_id(&app, &token, "other_expenses", "Intereses pagados").await;
        let isr = category_id(&app, &token, "income_tax", "ISR").await;
        expense(&app, &token, "2027-02-10", &rent, 20_000).await;
        expense(&app, &token, "2027-02-11", &wages, 7_000).await;
        expense(&app, &token, "2027-03-01", &rent, 40_000).await;
        expense(&app, &token, "2027-03-02", &ads, 10_000).await;
        expense(&app, &token, "2027-03-03", &office, 10_000).await;
        expense(&app, &token, "2027-03-04", &interest, 5_000).await;
        expense(&app, &token, "2027-03-05", &isr, 6_000).await;

        let query = "period=month&year=2027&month=3";
        let body = report(&app, &token, "expenses", query).await;
        let statement = report(&app, &token, "income-statement", query).await;
        assert_eq!(body["total"], 71_000, "{}", app.engine);
        let keys: Vec<&str> = body["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            vec![
                "cost_of_sales",
                "operating_expenses",
                "other_expenses",
                "income_tax"
            ]
        );
        for (key, section) in [
            ("cost_of_sales", "cost_of_sales"),
            ("operating_expenses", "operating_expenses"),
            ("other_expenses", "other_expenses"),
            ("income_tax", "income_tax_recorded"),
        ] {
            assert_eq!(
                level(&body, key)["total"],
                statement["statement"][section]["total"],
                "{} {key}",
                app.engine
            );
        }
        let opex = level(&body, "operating_expenses");
        assert_eq!(opex["label"], "Gastos de operación");
        assert_eq!(opex["total"], 60_000);
        assert_eq!(opex["share_bp"], 8_451);
        let lines: Vec<(String, i64, Value)> = opex["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["label"].as_str().unwrap().to_owned(),
                    l["amount"].as_i64().unwrap(),
                    l["share_bp"].clone(),
                )
            })
            .collect();
        assert_eq!(&lines[0], &("Renta".to_owned(), 40_000, json!(5_635)));
        assert_eq!(lines[1].2, json!(1_408));
        assert_eq!(lines[2].2, json!(1_408));
        assert_eq!(&lines[3], &("Sueldos".to_owned(), 0, json!(0)));
        assert_eq!(lines.len(), 4);
        assert_eq!(opex["lines"][0]["key"], format!("category:{rent}"));
        assert_eq!(
            opex["lines"][0]["previous"],
            json!({ "amount": 20_000, "change_bp": 10_000, "trend": "up" })
        );
        assert_eq!(opex["lines"][3]["previous"]["amount"], 7_000);
        assert_eq!(opex["previous"]["amount"], 27_000);
        assert_eq!(level(&body, "other_expenses")["lines"][0]["share_bp"], 704);
        assert_eq!(level(&body, "income_tax")["lines"][0]["label"], "ISR");
        assert_eq!(level(&body, "income_tax")["lines"][0]["share_bp"], 845);
        assert_eq!(level(&body, "cost_of_sales")["lines"], json!([]));
        assert_eq!(level(&body, "cost_of_sales")["share_bp"], 0);
        let mut sum = 0;
        for level in body["levels"].as_array().unwrap() {
            for line in level["lines"].as_array().unwrap() {
                sum += line["share_bp"].as_i64().unwrap();
            }
        }
        assert_eq!(sum, 10_000, "{}", app.engine);
        let level_sum: i64 = body["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["share_bp"].as_i64().unwrap())
            .sum();
        assert_eq!(level_sum, 10_000);
        assert_eq!(body["previous"]["amount"], 27_000);
        assert_eq!(body["last_year"]["amount"], 0);
        assert_eq!(notes(&body), Vec::<String>::new());

        let (status, _) = patch(
            &app,
            "/settings",
            &token,
            &json!({ "tax_regime": { "regime": "custom", "rate_bp": 3000, "basis": "income" } }),
        )
        .await;
        assert_eq!(status, 200);
        let estimated = report(&app, &token, "expenses", query).await;
        assert_eq!(level(&estimated, "income_tax")["total"], 6_000);
        assert_eq!(estimated["total"], 71_000);
        assert_eq!(
            notes(&estimated),
            vec!["isr_recorded_informative".to_owned()]
        );

        let empty = report(&app, &token, "expenses", "period=month&year=2027&month=4").await;
        assert_eq!(empty["total"], 0, "{}", app.engine);
        assert_eq!(level(&empty, "operating_expenses")["share_bp"], Value::Null);
        let rent_line = row(&level(&empty, "operating_expenses")["lines"], "Renta");
        assert_eq!(rent_line["amount"], 0);
        assert_eq!(rent_line["share_bp"], Value::Null);
        assert_eq!(rent_line["previous"]["amount"], 40_000);
    }
}

#[tokio::test]
async fn vat_cash_basis_by_month() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let services = category_id(&app, &token, "revenue", "Servicios").await;
        let repair = product(&app, &token, "Repair", "service", Some(&services)).await;
        let part = product(&app, &token, "Part", "resale", None).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let sale = sell(
            &app,
            &token,
            "2027-01-15",
            json!([taxed(&repair, "1", 100_000)]),
        )
        .await;
        let receivable = open_item(&app, &token, "receivable", &sale).await;
        settle(
            &app,
            &token,
            "/collections",
            "2027-02-10",
            &bank,
            &receivable,
            58_000,
        )
        .await;
        buy(
            &app,
            &token,
            "2027-02-20",
            cash(&bank),
            json!([taxed(&part, "1", 10_000)]),
        )
        .await;
        buy(
            &app,
            &token,
            "2027-03-20",
            cash(&bank),
            json!([taxed(&part, "2", 10_000)]),
        )
        .await;

        let body = report(&app, &token, "vat", "period=quarter&year=2027&quarter=1").await;
        assert_eq!(body["output_collected"], 8_000, "{}", app.engine);
        assert_eq!(body["input_paid"], 4_800);
        assert_eq!(body["net"], 3_200);
        assert_eq!(body["net_status"], "payable");
        assert_eq!(body["net_label"], "IVA a pagar");
        let froms: Vec<&str> = body["months"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["period"]["from"].as_str().unwrap())
            .collect();
        assert_eq!(froms, vec!["2027-01-01", "2027-02-01", "2027-03-01"]);
        let january = month(&body, "2027-01-01");
        assert_eq!(january["period"]["label"], "enero de 2027");
        assert_eq!(january["output_collected"], 0, "{}", app.engine);
        assert_eq!(january["input_paid"], 0);
        assert_eq!(january["net"], 0);
        assert_eq!(january["net_status"], "zero");
        let february = month(&body, "2027-02-01");
        assert_eq!(february["period"]["to"], "2027-02-28");
        assert_eq!(february["output_collected"], 8_000, "{}", app.engine);
        assert_eq!(february["input_paid"], 1_600);
        assert_eq!(february["net"], 6_400);
        assert_eq!(february["net_label"], "IVA a pagar");
        let march = month(&body, "2027-03-01");
        assert_eq!(march["net"], -3_200);
        assert_eq!(march["net_status"], "in_favour");
        assert_eq!(march["net_label"], "IVA a favor");

        let alone = report(&app, &token, "vat", "period=month&year=2027&month=2").await;
        assert_eq!(alone["net"], 6_400, "{}", app.engine);
        assert_eq!(
            alone["previous"],
            json!({ "amount": 0, "change_bp": null, "trend": "up" })
        );
        assert_eq!(alone["last_year"]["amount"], 0);
        let next = report(
            &app,
            &token,
            "vat",
            "period=month&year=2027&month=3&lang=en",
        )
        .await;
        assert_eq!(next["net_label"], "VAT in favour");
        assert_eq!(
            next["previous"],
            json!({ "amount": 6_400, "change_bp": -15_000, "trend": "down" })
        );

        let custom = report(
            &app,
            &token,
            "vat",
            "period=custom&from=2027-02-15&to=2027-03-10&compare=none",
        )
        .await;
        let ranges: Vec<(&str, &str)> = custom["months"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["period"]["from"].as_str().unwrap(),
                    m["period"]["to"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            ranges,
            vec![("2027-02-15", "2027-02-28"), ("2027-03-01", "2027-03-10")]
        );
        assert_eq!(custom["net"], -1_600);
        assert_eq!(custom["previous"], Value::Null);
    }
}

#[tokio::test]
async fn vat_pending_at_period_end() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let services = category_id(&app, &token, "revenue", "Servicios").await;
        let repair = product(&app, &token, "Repair", "service", Some(&services)).await;
        let part = product(&app, &token, "Part", "resale", None).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let sale = sell(
            &app,
            &token,
            "2027-01-15",
            json!([taxed(&repair, "1", 100_000)]),
        )
        .await;
        let purchase = buy(
            &app,
            &token,
            "2027-01-20",
            credit(),
            json!([taxed(&part, "1", 10_000)]),
        )
        .await;
        let receivable = open_item(&app, &token, "receivable", &sale).await;
        let payable = open_item(&app, &token, "payable", &purchase).await;
        settle(
            &app,
            &token,
            "/collections",
            "2027-02-10",
            &bank,
            &receivable,
            58_000,
        )
        .await;
        settle(
            &app,
            &token,
            "/payments",
            "2027-03-05",
            &bank,
            &payable,
            11_600,
        )
        .await;

        let january = report(&app, &token, "vat", "period=month&year=2027&month=1").await;
        assert_eq!(january["output_pending"], 16_000, "{}", app.engine);
        assert_eq!(january["input_pending"], 1_600);
        assert_eq!(january["net"], 0);
        let february = report(&app, &token, "vat", "period=month&year=2027&month=2").await;
        assert_eq!(february["output_pending"], 8_000, "{}", app.engine);
        assert_eq!(february["input_pending"], 1_600);
        let march = report(&app, &token, "vat", "period=month&year=2027&month=3").await;
        assert_eq!(march["output_pending"], 8_000, "{}", app.engine);
        assert_eq!(march["input_pending"], 0);
        assert_eq!(march["input_paid"], 1_600);
        assert_eq!(march["net"], -1_600);
        let quarter = report(&app, &token, "vat", "period=quarter&year=2027&quarter=1").await;
        assert_eq!(quarter["output_pending"], 8_000);
        assert_eq!(quarter["input_pending"], 0);
        assert_eq!(quarter["net"], 6_400);
    }
}

#[tokio::test]
async fn flow_reports_are_readable_by_any_role_and_documented() {
    for app in engines_at(today()).await {
        let viewer = app.viewer_token().await;
        for name in ["expenses", "sales", "vat"] {
            let body = report(&app, &viewer, name, "period=month&year=2027&month=3").await;
            assert_eq!(
                body["period"]["from"], "2027-03-01",
                "{} {name}",
                app.engine
            );
            let response = app
                .client
                .get(app.url(&format!(
                    "/api/v1/reports/{name}?period=month&year=2027&month=3"
                )))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 401, "{} {name}", app.engine);
            let (status, error) =
                get(&app, &format!("/reports/{name}?period=month"), &viewer).await;
            assert_eq!(status, 422, "{name}");
            assert_eq!(error["code"], "validation_error");
        }
    }
    let app = spawn_app_at(today()).await;
    let document: Value = app
        .client
        .get(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for (path, schema) in [
        ("/api/v1/reports/expenses", "ExpensesReport"),
        ("/api/v1/reports/sales", "SalesReport"),
        ("/api/v1/reports/vat", "VatReport"),
    ] {
        let operation = &document["paths"][path]["get"];
        assert_eq!(operation["tags"], json!(["reports"]), "{path}");
        assert_eq!(operation["security"], json!([{ "bearer": [] }]));
        assert!(operation["responses"]["422"].is_object(), "{path}");
        assert!(
            document["components"]["schemas"][schema].is_object(),
            "{schema}"
        );
    }
}
