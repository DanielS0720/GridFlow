mod common;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, category_id, created, engines_at, get, patch, post,
    spawn_app_at,
};
use gridflow_core::{IsrConfig, TaxRegime};
use serde_json::{Value, json};

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn report(app: &TestApp, token: &str, query: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/income-statement?{query}"), token).await;
    assert_eq!(status, 200, "{} {query}: {body}", app.engine);
    body
}

async fn product(
    app: &TestApp,
    token: &str,
    name: &str,
    kind: &str,
    revenue_category: &str,
) -> String {
    let unit = if kind == "service" { "hr" } else { "pza" };
    let body = json!({
        "name": name, "kind": kind, "unit": unit, "revenue_category_id": revenue_category,
    });
    id(&created(app, "/products", token, "product", &body).await)
}

async fn buy(app: &TestApp, token: &str, date: &str, product: &str, quantity: &str, price: i64) {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product, "quantity": quantity, "unit_price": price, "tax": "exempt",
        }],
    });
    created(app, "/purchases", token, "operation", &body).await;
}

async fn sell(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" }, "lines": lines,
    });
    created(app, "/sales", token, "operation", &body).await
}

async fn sell_cash(app: &TestApp, token: &str, date: &str, bank: &str, lines: Value) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "cash", "money_account_id": bank },
        "lines": lines,
    });
    created(app, "/sales", token, "operation", &body).await
}

fn line(product: &str, quantity: &str, price: i64) -> Value {
    json!({ "product_id": product, "quantity": quantity, "unit_price": price, "tax": "exempt" })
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

async fn set(app: &TestApp, token: &str, body: Value) {
    let (status, response) = patch(app, "/settings", token, &body).await;
    assert_eq!(status, 200, "{}: {response}", app.engine);
}

fn lines_of(section: &Value) -> Vec<(String, i64)> {
    section["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["label"].as_str().unwrap().to_owned(),
                l["amount"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn kpi<'a>(body: &'a Value, key: &str) -> &'a Value {
    body["kpis"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["key"] == key)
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

fn node_labels(body: &Value) -> Vec<String> {
    body["sankey"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["label"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn income_statement_for_a_month() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let services = category_id(&app, &token, "revenue", "Servicios").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let ads = category_id(&app, &token, "operating_expenses", "Publicidad").await;
        let cable = product(&app, &token, "Cable", "resale", &sales).await;
        let lamp = product(&app, &token, "Lamp", "resale", &services).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        buy(&app, &token, "2027-02-10", &cable, "100", 1_000).await;
        buy(&app, &token, "2027-02-10", &lamp, "10", 5_000).await;
        let usd_expense = json!({
            "date": "2027-02-20",
            "currency": "USD",
            "rate": "18",
            "payment": { "type": "credit" },
            "lines": [{
                "category_id": ads, "description": "Ads", "subtotal": 10_000, "tax": "exempt",
            }],
        });
        let usd = created(&app, "/expenses", &token, "operation", &usd_expense).await;

        let sale = sell(
            &app,
            &token,
            "2027-03-05",
            json!([line(&cable, "40", 2_500), line(&lamp, "4", 12_000)]),
        )
        .await;
        let return_body = json!({
            "date": "2027-03-10",
            "sale_id": sale["id"],
            "lines": [{ "source_line_no": 0, "quantity": "10" }],
        });
        created(&app, "/customer-returns", &token, "operation", &return_body).await;
        expense(&app, &token, "2027-03-15", &rent, 30_000).await;
        let shrinkage = json!({
            "date": "2027-03-20",
            "lines": [{
                "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "5",
            }],
        });
        created(
            &app,
            "/inventory-adjustments",
            &token,
            "operation",
            &shrinkage,
        )
        .await;
        let (_, payables) = get(&app, "/open-items?kind=payable", &token).await;
        let payable = payables["open_items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["operation_id"] == usd["id"])
            .unwrap()
            .clone();
        let payment = json!({
            "date": "2027-03-25",
            "money_account_id": bank,
            "amount": 185_000,
            "allocations": [{ "open_item_id": id(&payable), "amount": 10_000 }],
        });
        created(&app, "/payments", &token, "operation", &payment).await;

        let body = report(&app, &token, "period=month&year=2027&month=3").await;
        assert_eq!(body["period"]["from"], "2027-03-01", "{}", app.engine);
        assert_eq!(body["period"]["to"], "2027-03-31");
        assert_eq!(body["period"]["label"], "marzo de 2027");
        assert_eq!(body["currency"], "MXN");
        assert_eq!(body["lang"], "es");
        let s = &body["statement"];
        assert_eq!(
            lines_of(&s["revenue"]),
            vec![
                ("Ventas".to_owned(), 75_000),
                ("Servicios".to_owned(), 48_000)
            ],
            "{}",
            app.engine
        );
        assert_eq!(s["revenue"]["total"], 123_000);
        assert_eq!(s["revenue"]["label"], "Ingresos");
        assert_eq!(
            lines_of(&s["cost_of_sales"]),
            vec![
                ("Sin categoría".to_owned(), 50_000),
                ("Mermas".to_owned(), 5_000)
            ]
        );
        assert_eq!(s["cost_of_sales"]["lines"][1]["key"], "shrinkage");
        assert_eq!(s["cost_of_sales"]["total"], 55_000);
        assert_eq!(s["gross_profit"], 68_000);
        assert_eq!(
            lines_of(&s["operating_expenses"]),
            vec![("Renta".to_owned(), 30_000)]
        );
        assert_eq!(s["operating_profit"], 38_000);
        assert_eq!(s["other_income"]["total"], 0);
        assert_eq!(
            lines_of(&s["other_expenses"]),
            vec![("Pérdida cambiaria".to_owned(), 5_000)]
        );
        assert_eq!(s["profit_before_tax"], 33_000);
        assert_eq!(s["income_tax_recorded"]["total"], 0);
        assert_eq!(s["isr_estimate"], Value::Null);
        assert_eq!(s["net_profit"], 33_000);
        assert_eq!(s["unposted_depreciation"], 0);

        let revenue = kpi(&body, "revenue");
        assert_eq!(revenue["label"], "Ingresos");
        assert_eq!(revenue["amount"], 123_000);
        assert_eq!(revenue["margin_bp"], Value::Null);
        assert_eq!(revenue["previous"]["amount"], 0);
        assert_eq!(revenue["previous"]["change_bp"], Value::Null);
        assert_eq!(revenue["previous"]["trend"], "up");
        assert_eq!(kpi(&body, "gross_profit")["amount"], 68_000);
        assert_eq!(kpi(&body, "gross_profit")["margin_bp"], 5_528);
        assert_eq!(kpi(&body, "operating_profit")["amount"], 38_000);
        assert_eq!(kpi(&body, "operating_profit")["margin_bp"], 3_089);
        assert_eq!(kpi(&body, "net_profit")["label"], "Utilidad neta");
        assert_eq!(kpi(&body, "net_profit")["amount"], 33_000);
        assert_eq!(kpi(&body, "net_profit")["margin_bp"], 2_683);
        assert_eq!(body["previous"]["period"]["from"], "2027-02-01");
        assert_eq!(
            body["previous"]["statement"]["operating_expenses"]["total"],
            180_000
        );
        assert_eq!(body["last_year"]["period"]["from"], "2026-03-01");
        assert_eq!(notes(&body), Vec::<String>::new());

        let labels = node_labels(&body);
        for expected in [
            "Ventas",
            "Servicios",
            "Ingresos",
            "Costo de ventas",
            "Utilidad bruta",
            "Mermas",
            "Utilidad antes de impuestos",
            "Utilidad neta",
        ] {
            assert!(
                labels.contains(&expected.to_owned()),
                "{} {expected}: {labels:?}",
                app.engine
            );
        }
        let net = body["sankey"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "net_profit")
            .unwrap();
        assert_eq!(net["value"], 33_000);
        assert_eq!(net["kind"], "profit");
        assert!(!body["sankey"]["links"].as_array().unwrap().is_empty());

        let alone = report(&app, &token, "period=month&year=2027&month=3&compare=none").await;
        assert_eq!(alone["previous"], Value::Null);
        assert_eq!(alone["last_year"], Value::Null);
        assert_eq!(kpi(&alone, "revenue")["previous"], Value::Null);
        assert_eq!(alone["statement"], body["statement"]);
    }
}

#[tokio::test]
async fn quarter_compares_previous_and_last_year() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let cable = product(&app, &token, "Cable", "resale", &sales).await;
        buy(&app, &token, "2025-12-01", &cable, "1000", 100).await;
        sell(
            &app,
            &token,
            "2026-02-10",
            json!([line(&cable, "16", 1_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2026-11-10",
            json!([line(&cable, "8", 1_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2027-02-10",
            json!([line(&cable, "12", 1_000)]),
        )
        .await;

        let body = report(&app, &token, "period=quarter&year=2027&quarter=1").await;
        assert_eq!(body["period"]["from"], "2027-01-01", "{}", app.engine);
        assert_eq!(body["period"]["to"], "2027-03-31");
        assert_eq!(body["previous"]["period"]["from"], "2026-10-01");
        assert_eq!(body["previous"]["period"]["to"], "2026-12-31");
        assert_eq!(body["last_year"]["period"]["from"], "2026-01-01");
        assert_eq!(body["last_year"]["period"]["to"], "2026-03-31");
        assert_eq!(body["previous"]["statement"]["revenue"]["total"], 8_000);
        assert_eq!(body["last_year"]["statement"]["revenue"]["total"], 16_000);

        let revenue = kpi(&body, "revenue");
        assert_eq!(revenue["amount"], 12_000, "{}", app.engine);
        assert_eq!(
            revenue["previous"],
            json!({ "amount": 8_000, "change_bp": 5_000, "trend": "up" })
        );
        assert_eq!(
            revenue["last_year"],
            json!({ "amount": 16_000, "change_bp": -2_500, "trend": "down" })
        );
        let gross = kpi(&body, "gross_profit");
        assert_eq!(gross["amount"], 10_800);
        assert_eq!(gross["margin_bp"], 9_000);
        assert_eq!(
            gross["previous"],
            json!({ "amount": 7_200, "change_bp": 5_000, "trend": "up" })
        );
        assert_eq!(
            gross["last_year"],
            json!({ "amount": 14_400, "change_bp": -2_500, "trend": "down" })
        );
        assert_eq!(kpi(&body, "net_profit")["previous"]["change_bp"], 5_000);

        let previous_only = report(
            &app,
            &token,
            "period=quarter&year=2027&quarter=1&compare=previous",
        )
        .await;
        assert_eq!(previous_only["last_year"], Value::Null);
        assert_eq!(
            previous_only["previous"]["statement"]["revenue"]["total"],
            8_000
        );
        assert_eq!(kpi(&previous_only, "revenue")["last_year"], Value::Null);
        let last_year_only = report(
            &app,
            &token,
            "period=quarter&year=2027&quarter=1&compare=last_year",
        )
        .await;
        assert_eq!(last_year_only["previous"], Value::Null);
        assert_eq!(
            kpi(&last_year_only, "revenue")["last_year"]["amount"],
            16_000
        );
    }
}

#[tokio::test]
async fn fiscal_year_starting_april_uses_fiscal_quarters() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        set(&app, &token, json!({ "fiscal_year_start_month": 4 })).await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = product(&app, &token, "Repair", "service", &sales).await;
        sell(
            &app,
            &token,
            "2026-05-10",
            json!([line(&repair, "1", 3_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2027-03-31",
            json!([line(&repair, "1", 2_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2027-04-01",
            json!([line(&repair, "1", 7_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2027-06-30",
            json!([line(&repair, "1", 1_000)]),
        )
        .await;

        let body = report(&app, &token, "period=quarter&year=2027&quarter=1").await;
        assert_eq!(body["period"]["from"], "2027-04-01", "{}", app.engine);
        assert_eq!(body["period"]["to"], "2027-06-30");
        assert_eq!(body["statement"]["revenue"]["total"], 8_000);
        assert_eq!(body["previous"]["period"]["from"], "2027-01-01");
        assert_eq!(body["previous"]["period"]["to"], "2027-03-31");
        assert_eq!(body["previous"]["statement"]["revenue"]["total"], 2_000);
        assert_eq!(body["last_year"]["period"]["from"], "2026-04-01");
        assert_eq!(body["last_year"]["statement"]["revenue"]["total"], 3_000);

        let year = report(&app, &token, "period=year&year=2026").await;
        assert_eq!(year["period"]["from"], "2026-04-01");
        assert_eq!(year["period"]["to"], "2027-03-31");
        assert_eq!(year["statement"]["revenue"]["total"], 5_000);
    }
}

#[tokio::test]
async fn unposted_depreciation_is_included_and_noted() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let asset = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "name": "Desk",
            "category": "furniture",
            "subtotal": 1_200_000,
            "tax": "exempt",
            "in_service_date": "2027-01-10",
        });
        created(&app, "/fixed-assets", &token, "operation", &asset).await;
        let (status, closed) = post(
            &app,
            "/periods/close",
            &token,
            &json!({ "through": "2027-02-28" }),
        )
        .await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);

        let february = report(&app, &token, "period=month&year=2027&month=2").await;
        assert_eq!(
            lines_of(&february["statement"]["operating_expenses"]),
            vec![("Depreciación".to_owned(), 10_000)],
            "{}",
            app.engine
        );
        assert_eq!(february["statement"]["unposted_depreciation"], 0);
        assert!(!notes(&february).contains(&"unposted_depreciation".to_owned()));

        let quarter = report(&app, &token, "period=quarter&year=2027&quarter=1").await;
        assert_eq!(
            lines_of(&quarter["statement"]["operating_expenses"]),
            vec![("Depreciación".to_owned(), 20_000)],
            "{}",
            app.engine
        );
        assert_eq!(
            quarter["statement"]["operating_expenses"]["lines"][0]["key"],
            "depreciation"
        );
        assert_eq!(quarter["statement"]["unposted_depreciation"], 10_000);
        assert_eq!(quarter["statement"]["net_profit"], -20_000);
        assert_eq!(notes(&quarter), vec!["unposted_depreciation".to_owned()]);
        assert!(node_labels(&quarter).contains(&"Pérdida neta".to_owned()));

        let april = report(&app, &token, "period=month&year=2027&month=4").await;
        assert_eq!(april["statement"]["unposted_depreciation"], 10_000);
    }
}

#[tokio::test]
async fn resico_estimate_by_month() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        set(
            &app,
            &token,
            json!({ "tax_regime": { "regime": "resico_pf" } }),
        )
        .await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = product(&app, &token, "Repair", "service", &sales).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        sell_cash(
            &app,
            &token,
            "2027-01-20",
            &bank,
            json!([line(&repair, "1", 2_000_000)]),
        )
        .await;
        sell_cash(
            &app,
            &token,
            "2027-02-20",
            &bank,
            json!([line(&repair, "1", 3_000_000)]),
        )
        .await;
        sell(
            &app,
            &token,
            "2027-03-20",
            json!([line(&repair, "1", 900_000)]),
        )
        .await;

        let body = report(&app, &token, "period=quarter&year=2027&quarter=1").await;
        let s = &body["statement"];
        assert_eq!(s["revenue"]["total"], 5_900_000, "{}", app.engine);
        assert_eq!(s["isr_estimate"]["regime"], "resico_pf");
        assert_eq!(s["isr_estimate"]["label"], "ISR estimado");
        assert_eq!(s["isr_estimate"]["basis_amount"], 5_000_000);
        assert_eq!(s["isr_estimate"]["rate_bp"], Value::Null);
        assert_eq!(s["isr_estimate"]["amount"], 53_000);
        assert_eq!(s["isr_estimate"]["exceeds_resico_limit"], false);
        assert_eq!(s["profit_before_tax"], 5_900_000);
        assert_eq!(s["net_profit"], 5_847_000);
        assert_eq!(
            notes(&body),
            vec![
                "isr_estimate".to_owned(),
                "isr_recorded_informative".to_owned()
            ]
        );
        assert!(node_labels(&body).contains(&"ISR estimado".to_owned()));

        let january = report(&app, &token, "period=month&year=2027&month=1").await;
        assert_eq!(january["statement"]["isr_estimate"]["amount"], 20_000);
    }
}

#[tokio::test]
async fn custom_regime_net_uses_estimate() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        set(
            &app,
            &token,
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 3000, "basis": "operating_profit" } }),
        )
        .await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let isr = category_id(&app, &token, "income_tax", "ISR").await;
        let repair = product(&app, &token, "Repair", "service", &sales).await;
        sell(
            &app,
            &token,
            "2027-03-05",
            json!([line(&repair, "1", 100_000)]),
        )
        .await;
        expense(&app, &token, "2027-03-17", &isr, 5_000).await;

        let body = report(&app, &token, "period=month&year=2027&month=3").await;
        let s = &body["statement"];
        assert_eq!(s["operating_profit"], 100_000, "{}", app.engine);
        assert_eq!(s["income_tax_recorded"]["total"], 5_000);
        assert_eq!(
            lines_of(&s["income_tax_recorded"]),
            vec![("ISR".to_owned(), 5_000)]
        );
        assert_eq!(s["isr_estimate"]["regime"], "custom");
        assert_eq!(s["isr_estimate"]["rate_bp"], 3_000);
        assert_eq!(s["isr_estimate"]["amount"], 30_000);
        assert_eq!(s["net_profit"], 70_000);
        assert_eq!(kpi(&body, "net_profit")["amount"], 70_000);
        assert_eq!(kpi(&body, "net_profit")["margin_bp"], 7_000);
        assert!(notes(&body).contains(&"isr_recorded_informative".to_owned()));

        set(&app, &token, json!({ "tax_regime": { "regime": "none" } })).await;
        let off = report(&app, &token, "period=month&year=2027&month=3").await;
        assert_eq!(off["statement"]["isr_estimate"], Value::Null);
        assert_eq!(off["statement"]["net_profit"], 95_000);
        assert_eq!(notes(&off), Vec::<String>::new());
    }
}

#[tokio::test]
async fn invalid_stored_regime_is_noted_without_an_estimate() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = product(&app, &token, "Repair", "service", &sales).await;
        sell(
            &app,
            &token,
            "2027-03-05",
            json!([line(&repair, "1", 100_000)]),
        )
        .await;
        let broken = IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(3000),
            basis: None,
        };
        app.store()
            .update_settings(None, None, None, Some(broken), None, None)
            .await
            .unwrap();

        let body = report(&app, &token, "period=month&year=2027&month=3").await;
        assert_eq!(
            body["statement"]["isr_estimate"],
            Value::Null,
            "{}",
            app.engine
        );
        assert_eq!(body["statement"]["net_profit"], 100_000);
        assert_eq!(notes(&body), vec!["isr_config_invalid".to_owned()]);
    }
}

#[tokio::test]
async fn cancelled_closed_period_sale_lands_in_later_month() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = product(&app, &token, "Repair", "service", &sales).await;
        let sale = sell(
            &app,
            &token,
            "2027-01-15",
            json!([line(&repair, "1", 12_000)]),
        )
        .await;
        let january_before = report(&app, &token, "period=month&year=2027&month=1").await;
        let (status, closed) = post(
            &app,
            "/periods/close",
            &token,
            &json!({ "through": "2027-01-31" }),
        )
        .await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        let path = format!("/operations/{}/cancel", id(&sale));
        let (status, cancelled) = post(&app, &path, &token, &json!({ "date": "2027-02-10" })).await;
        assert_eq!(status, 201, "{}: {cancelled}", app.engine);

        let january = report(&app, &token, "period=month&year=2027&month=1").await;
        assert_eq!(
            january["statement"], january_before["statement"],
            "{}",
            app.engine
        );
        assert_eq!(january["statement"]["revenue"]["total"], 12_000);

        let february = report(&app, &token, "period=month&year=2027&month=2").await;
        assert_eq!(
            lines_of(&february["statement"]["revenue"]),
            vec![("Ventas".to_owned(), -12_000)],
            "{}",
            app.engine
        );
        assert_eq!(february["statement"]["net_profit"], -12_000);
        assert_eq!(
            february["sankey"],
            json!({ "nodes": [], "links": [], "groups": [] })
        );
        assert_eq!(notes(&february), vec!["sankey_unavailable".to_owned()]);

        let quarter = report(&app, &token, "period=quarter&year=2027&quarter=1").await;
        assert_eq!(quarter["statement"]["revenue"]["total"], 0);
    }
}

#[tokio::test]
async fn report_query_errors() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    for query in [
        "",
        "period=month&month=3",
        "period=month&year=2027",
        "period=month&year=2027&month=13",
        "period=month&year=2027&month=3&quarter=1",
        "period=quarter&year=2027&quarter=5",
        "period=quarter&year=2027",
        "period=quarter&year=2027&quarter=1&month=2",
        "period=year",
        "period=year&year=2027&from=2027-01-01",
        "period=custom&from=2027-01-01",
        "period=custom&from=2020-01-01&to=2025-01-01",
        "period=custom&from=2027-03-02&to=2027-03-01",
        "period=custom&from=2027-01-01&to=2027-01-31&year=2027",
        "period=week&year=2027",
        "period=month&year=2027&month=3&compare=sometimes",
        "period=month&year=2027&month=3&lang=fr",
        "period=month&year=2027&month=3&as_of=2027-03-31",
        "period=month&year=2027&month=3&color=red",
        "period=year&year=0",
    ] {
        assert_error(
            &app,
            get(&app, &format!("/reports/income-statement?{query}"), &token).await,
            422,
            "validation_error",
        );
    }
    let longest = report(&app, &token, "period=custom&from=2020-01-01&to=2024-12-31").await;
    assert_eq!(longest["period"]["to"], "2024-12-31");
    let one_day = report(&app, &token, "period=custom&from=2027-03-01&to=2027-03-01").await;
    assert_eq!(one_day["previous"]["period"]["from"], "2027-02-28");
    assert_eq!(one_day["previous"]["period"]["to"], "2027-02-28");
    assert_eq!(one_day["last_year"]["period"]["from"], "2026-03-01");
}

#[tokio::test]
async fn english_labels() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let cable = product(&app, &token, "Cable", "resale", &sales).await;
        buy(&app, &token, "2027-02-10", &cable, "10", 1_000).await;
        sell(
            &app,
            &token,
            "2027-03-05",
            json!([line(&cable, "4", 2_500)]),
        )
        .await;
        let shrinkage = json!({
            "date": "2027-03-20",
            "lines": [{
                "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "1",
            }],
        });
        created(
            &app,
            "/inventory-adjustments",
            &token,
            "operation",
            &shrinkage,
        )
        .await;

        let body = report(&app, &token, "period=month&year=2027&month=3&lang=en").await;
        assert_eq!(body["lang"], "en", "{}", app.engine);
        assert_eq!(body["period"]["label"], "March 2027");
        assert_eq!(body["statement"]["revenue"]["label"], "Revenue");
        assert_eq!(
            lines_of(&body["statement"]["revenue"]),
            vec![("Ventas".to_owned(), 10_000)]
        );
        assert_eq!(
            lines_of(&body["statement"]["cost_of_sales"]),
            vec![
                ("Uncategorized".to_owned(), 4_000),
                ("Shrinkage".to_owned(), 1_000)
            ]
        );
        assert_eq!(kpi(&body, "gross_profit")["label"], "Gross profit");
        assert_eq!(kpi(&body, "operating_profit")["label"], "Operating profit");
        let labels = node_labels(&body);
        for expected in [
            "Revenue",
            "Cost of sales",
            "Gross profit",
            "Profit before tax",
            "Net profit",
        ] {
            assert!(
                labels.contains(&expected.to_owned()),
                "{expected}: {labels:?}"
            );
        }

        set(&app, &token, json!({ "report_language": "en" })).await;
        let default = report(&app, &token, "period=month&year=2027&month=3").await;
        assert_eq!(default["lang"], "en");
        assert_eq!(default["statement"]["revenue"]["label"], "Revenue");
        let spanish = report(&app, &token, "period=month&year=2027&month=3&lang=es").await;
        assert_eq!(spanish["lang"], "es");
        assert_eq!(spanish["statement"]["revenue"]["label"], "Ingresos");
        assert_eq!(spanish["period"]["label"], "marzo de 2027");
    }
}

#[tokio::test]
async fn viewer_can_read_reports() {
    for app in engines_at(today()).await {
        let viewer = app.viewer_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let owner = app.owner_token().await;
        for token in [&viewer, &bookkeeper, &owner] {
            let body = report(&app, token, "period=month&year=2027&month=3").await;
            assert_eq!(body["statement"]["net_profit"], 0, "{}", app.engine);
            assert_eq!(
                body["sankey"],
                json!({ "nodes": [], "links": [], "groups": [] })
            );
            assert_eq!(kpi(&body, "revenue")["margin_bp"], Value::Null);
        }
        let response = app
            .client
            .get(app.url("/api/v1/reports/income-statement?period=month&year=2027&month=3"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{}", app.engine);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_income_statement() {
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
    let operation = &document["paths"]["/api/v1/reports/income-statement"]["get"];
    assert_eq!(operation["tags"], json!(["reports"]));
    assert_eq!(operation["security"], json!([{ "bearer": [] }]));
    let names: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    for name in [
        "period", "year", "month", "quarter", "from", "to", "compare", "lang",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    for status in ["200", "401", "422"] {
        assert!(operation["responses"][status].is_object(), "{status}");
    }
    assert!(document["components"]["schemas"]["IncomeStatementReport"].is_object());
}
