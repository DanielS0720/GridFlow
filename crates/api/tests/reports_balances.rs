mod common;

use std::sync::Arc;

use chrono::NaiveDate;
use common::bakery::bakery;
use common::{
    TestApp, account, assert_error, category_id, created, engines_at, get, post, spawn_app_at,
};
use gridflow_api::clock::FixedClock;
use gridflow_api::reports::build::money::money_accounts;
use gridflow_api::reports::pdf::Template;
use gridflow_api::reports::query::ReportQuery;
use gridflow_api::routes::reports::pdf_document;
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies,
};
use gridflow_core::{AccountRef, DateRange, SystemAccount};
use serde_json::{Value, json};

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn report(app: &TestApp, token: &str, name: &str, query: &str) -> Value {
    let (status, body) = get(app, &format!("/reports/{name}?{query}"), token).await;
    assert_eq!(status, 200, "{} {name} {query}: {body}", app.engine);
    body
}

async fn ledger(app: &TestApp, account: SystemAccount, on: &str) -> i64 {
    app.store()
        .account_balance(&AccountRef::System(account), date(on))
        .await
        .unwrap()
}

async fn goods(app: &TestApp, token: &str, name: &str, sku: Option<&str>) -> String {
    let mut body = json!({ "name": name, "kind": "resale", "unit": "pza" });
    if let Some(sku) = sku {
        body["sku"] = json!(sku);
    }
    id(&created(app, "/products", token, "product", &body).await)
}

async fn service(app: &TestApp, token: &str) -> String {
    let body = json!({ "name": "Repair", "kind": "service", "unit": "hr" });
    id(&created(app, "/products", token, "product", &body).await)
}

async fn contact(app: &TestApp, token: &str, name: &str, kind: &str) -> String {
    let body = json!({ "name": name, "kind": kind });
    id(&created(app, "/contacts", token, "contact", &body).await)
}

fn line(product: &str, quantity: &str, price: i64) -> Value {
    json!({ "product_id": product, "quantity": quantity, "unit_price": price, "tax": "exempt" })
}

fn taxed(product: &str, quantity: &str, price: i64) -> Value {
    json!({
        "product_id": product, "quantity": quantity, "unit_price": price,
        "tax": { "rate": { "basis_points": 1600 } },
    })
}

async fn buy(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" }, "lines": lines,
    });
    created(app, "/purchases", token, "operation", &body).await
}

async fn sell(app: &TestApp, token: &str, body: Value) -> Value {
    created(app, "/sales", token, "operation", &body).await
}

async fn sell_on_credit(
    app: &TestApp,
    token: &str,
    date: &str,
    due: Option<&str>,
    contact: Option<&str>,
    lines: Value,
) -> Value {
    let mut payment = json!({ "type": "credit" });
    if let Some(due) = due {
        payment["due_date"] = json!(due);
    }
    let mut body = json!({ "date": date, "currency": "MXN", "payment": payment, "lines": lines });
    if let Some(contact) = contact {
        body["contact_id"] = json!(contact);
    }
    sell(app, token, body).await
}

async fn sell_cash(app: &TestApp, token: &str, date: &str, bank: &str, lines: Value) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "cash", "money_account_id": bank },
        "lines": lines,
    });
    sell(app, token, body).await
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

async fn adjust(app: &TestApp, token: &str, date: &str, lines: Value) -> Value {
    let body = json!({ "date": date, "lines": lines });
    created(app, "/inventory-adjustments", token, "operation", &body).await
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
) -> Value {
    let body = json!({
        "date": date,
        "money_account_id": bank,
        "amount": amount,
        "allocations": [{ "open_item_id": item, "amount": amount }],
    });
    created(app, path, token, "operation", &body).await
}

fn find<'a>(rows: &'a Value, key: &str, value: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r[key] == value)
        .unwrap_or_else(|| panic!("{key}={value}: {rows}"))
}

fn amounts(rows: &Value, key: &str) -> Vec<(String, i64)> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r[key].as_str().unwrap_or("").to_owned(),
                r["amount"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn inventory_value_equals_ledger_at_as_of() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let cable = goods(&app, &token, "Cable", Some("CAB-1")).await;
        let plug = goods(&app, &token, "Plug", None).await;
        buy(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "100", 1_000)]),
        )
        .await;
        sell_on_credit(
            &app,
            &token,
            "2027-01-15",
            None,
            None,
            json!([line(&cable, "30", 2_000)]),
        )
        .await;
        let undone = sell_on_credit(
            &app,
            &token,
            "2027-01-20",
            None,
            None,
            json!([line(&cable, "10", 2_000)]),
        )
        .await;
        close(&app, &token, "2027-01-31").await;
        let january_before =
            report(&app, &token, "inventory", "period=month&year=2027&month=1").await;
        cancel(&app, &token, &undone, "2027-02-10").await;
        buy(
            &app,
            &token,
            "2027-02-12",
            json!([line(&plug, "0.75", 1_001)]),
        )
        .await;

        let january = report(&app, &token, "inventory", "period=month&year=2027&month=1").await;
        assert_eq!(january, january_before, "{}", app.engine);
        assert_eq!(january["as_of"], "2027-01-31", "{}", app.engine);
        assert_eq!(january["total_value"], 60_000, "{}", app.engine);
        assert_eq!(
            january["total_value"],
            ledger(&app, SystemAccount::Inventory, "2027-01-31").await
        );
        let row = find(&january["rows"], "name", "Cable");
        assert_eq!(row["product_id"], cable);
        assert_eq!(row["sku"], "CAB-1");
        assert_eq!(row["on_hand"], "60");
        assert_eq!(row["value"], 60_000);
        assert_eq!(row["unit_cost"], 1_000);

        let february = report(&app, &token, "inventory", "period=month&year=2027&month=2").await;
        assert_eq!(february["as_of"], "2027-02-28");
        assert_eq!(february["total_value"], 70_751, "{}", app.engine);
        assert_eq!(
            february["total_value"],
            ledger(&app, SystemAccount::Inventory, "2027-02-28").await
        );
        assert_eq!(february["previous_total_value"], 60_000);
        assert_eq!(february["previous_period"]["to"], "2027-01-31");
        let plug_row = find(&february["rows"], "name", "Plug");
        assert_eq!(plug_row["sku"], Value::Null);
        assert_eq!(plug_row["on_hand"], "0.75");
        assert_eq!(plug_row["value"], 751);
        assert_eq!(plug_row["unit_cost"], 1_001);
        let names: Vec<&str> = february["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["Cable", "Plug"]);

        let now = report(&app, &token, "inventory", "compare=none").await;
        assert_eq!(now["as_of"], "2027-04-15");
        assert_eq!(now["total_value"], february["total_value"]);
        assert_eq!(now["previous_total_value"], Value::Null);
    }
}

#[tokio::test]
async fn inventory_rows_carry_kind_and_unit() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let b = bakery(&app, &token).await;
    let candle = goods(&app, &token, "Vela", None).await;
    buy(&app, &token, "2027-01-04", json!([line(&candle, "3", 500)])).await;
    adjust(
        &app,
        &token,
        "2027-01-06",
        json!([{ "product_id": b.flour, "kind": "shrinkage", "direction": "out", "quantity": "0.5" }]),
    )
    .await;

    let body = report(&app, &token, "inventory", "period=month&year=2027&month=1").await;
    let rows: Vec<(&str, &str, &str, &str)> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap();
            (text("name"), text("kind"), text("on_hand"), text("unit"))
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Azúcar", "raw_material", "10", "kg"),
            ("Harina", "raw_material", "24.5", "kg"),
            ("Huevo", "raw_material", "180", "pza"),
            ("Leche", "raw_material", "12", "L"),
            ("Mantequilla", "raw_material", "2000", "g"),
            ("Vela", "resale", "3", "pza"),
        ]
    );
    let lost = find(&body["shrinkage"]["rows"], "name", "Harina");
    assert_eq!(
        (&lost["quantity"], &lost["unit"]),
        (&json!("0.5"), &json!("kg"))
    );
}

#[tokio::test]
async fn kind_subtotals_add_up() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let january = "period=month&year=2027&month=1";
        let empty = report(&app, &token, "inventory", january).await;
        assert_eq!(empty["by_kind"], json!([]), "{}", app.engine);

        let b = bakery(&app, &token).await;
        let order = json!({ "date": "2027-01-05", "product_id": b.cake, "quantity": "10" });
        created(&app, "/production-orders", &token, "operation", &order).await;
        for (lang, raw, finished) in [
            ("es", "Materias primas", "Productos terminados"),
            ("en", "Raw materials", "Finished goods"),
        ] {
            let query = format!("{january}&lang={lang}");
            let body = report(&app, &token, "inventory", &query).await;
            assert_eq!(
                body["by_kind"],
                json!([
                    { "kind": "raw_material", "label": raw, "value": 152_900 },
                    { "kind": "finished_good", "label": finished, "value": 49_700 },
                ]),
                "{}",
                app.engine
            );
            assert_eq!(body["total_value"], 202_600, "{}", app.engine);
        }
        assert_eq!(
            ledger(&app, SystemAccount::Inventory, "2027-01-31").await,
            202_600
        );

        let candle = goods(&app, &token, "Vela", None).await;
        buy(&app, &token, "2027-01-06", json!([line(&candle, "3", 500)])).await;
        let body = report(&app, &token, "inventory", january).await;
        assert_eq!(
            body["by_kind"][0],
            json!({ "kind": "resale", "label": "Mercancía de reventa", "value": 1_500 }),
            "{}",
            app.engine
        );
        assert_eq!(body["total_value"], 204_100, "{}", app.engine);
        let kinds: Vec<i64> = body["by_kind"]
            .as_array()
            .unwrap()
            .iter()
            .map(|kind| kind["value"].as_i64().unwrap())
            .collect();
        assert_eq!(kinds, [1_500, 152_900, 49_700], "{}", app.engine);
        assert_eq!(kinds.iter().sum::<i64>(), 204_100, "{}", app.engine);
    }
}

#[tokio::test]
async fn inventory_shrinkage_of_period() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let cable = goods(&app, &token, "Cable", None).await;
        let plug = goods(&app, &token, "Plug", None).await;
        buy(
            &app,
            &token,
            "2027-01-05",
            json!([line(&cable, "100", 1_000), line(&plug, "10", 500)]),
        )
        .await;
        adjust(
            &app,
            &token,
            "2027-02-10",
            json!([{ "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "1" }]),
        )
        .await;
        adjust(
            &app,
            &token,
            "2027-03-05",
            json!([
                { "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "5" },
                { "product_id": plug, "kind": "shrinkage", "direction": "out", "quantity": "2" },
            ]),
        )
        .await;
        adjust(
            &app,
            &token,
            "2027-03-08",
            json!([
                { "product_id": cable, "kind": "count", "direction": "out", "quantity": "2" },
                { "product_id": plug, "kind": "count", "direction": "in", "quantity": "1", "value_base": 450 },
            ]),
        )
        .await;
        let undone = adjust(
            &app,
            &token,
            "2027-03-12",
            json!([{ "product_id": plug, "kind": "shrinkage", "direction": "out", "quantity": "1" }]),
        )
        .await;
        cancel(&app, &token, &undone, "2027-03-20").await;

        let query = "period=month&year=2027&month=3";
        let body = report(&app, &token, "inventory", query).await;
        let statement = report(&app, &token, "income-statement", query).await;
        let shrinkage = &body["shrinkage"];
        assert_eq!(shrinkage["label"], "Mermas", "{}", app.engine);
        assert_eq!(shrinkage["total"], 6_000, "{}", app.engine);
        let statement_shrinkage = statement["statement"]["cost_of_sales"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["key"] == "shrinkage")
            .unwrap()["amount"]
            .clone();
        assert_eq!(shrinkage["total"], statement_shrinkage);
        assert_eq!(
            amounts(&shrinkage["rows"], "name"),
            vec![("Cable".to_owned(), 5_000), ("Plug".to_owned(), 1_000)],
            "{}",
            app.engine
        );
        assert_eq!(find(&shrinkage["rows"], "name", "Cable")["quantity"], "5");
        assert_eq!(find(&shrinkage["rows"], "name", "Plug")["product_id"], plug);
        assert_eq!(shrinkage["unclassified"], json!([]));
        assert_eq!(body["total_value"], 96_450, "{}", app.engine);
        assert_eq!(
            body["total_value"],
            ledger(&app, SystemAccount::Inventory, "2027-03-31").await
        );

        let february = report(&app, &token, "inventory", "period=month&year=2027&month=2").await;
        assert_eq!(february["shrinkage"]["total"], 1_000);
        let april = report(&app, &token, "inventory", "").await;
        assert_eq!(april["shrinkage"]["total"], 0);
        assert_eq!(april["shrinkage"]["rows"], json!([]));
    }
}

#[tokio::test]
async fn receivables_ageing_buckets() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let beta = contact(&app, &token, "Beta", "customer").await;
        let alfa = contact(&app, &token, "alfa", "customer").await;
        for (due, contact, price) in [
            (Some("2027-04-05"), Some(&beta), 1_000),
            (Some("2027-03-06"), Some(&beta), 2_000),
            (Some("2027-02-04"), Some(&alfa), 3_000),
            (Some("2027-01-05"), Some(&alfa), 4_000),
            (Some("2027-05-15"), None, 5_000),
            (None, Some(&alfa), 6_000),
        ] {
            sell_on_credit(
                &app,
                &token,
                "2027-01-01",
                due,
                contact.map(String::as_str),
                json!([line(&repair, "1", price)]),
            )
            .await;
        }

        let body = report(&app, &token, "receivables", "as_of=2027-04-15").await;
        assert_eq!(body["as_of"], "2027-04-15", "{}", app.engine);
        assert_eq!(body["currency"], "MXN");
        let rows: Vec<(i64, Value, String)> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["outstanding_base"].as_i64().unwrap(),
                    r["days_overdue"].clone(),
                    r["bucket"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (4_000, json!(100), "over_90".to_owned()),
                (3_000, json!(70), "d61_90".to_owned()),
                (2_000, json!(40), "d31_60".to_owned()),
                (1_000, json!(10), "d1_30".to_owned()),
                (5_000, json!(0), "not_due".to_owned()),
                (6_000, Value::Null, "no_due_date".to_owned()),
            ],
            "{}",
            app.engine
        );
        let first = &body["rows"][0];
        assert_eq!(first["contact"], "alfa");
        assert_eq!(first["contact_id"], alfa);
        assert_eq!(first["currency"], "MXN");
        assert_eq!(first["outstanding"], 4_000);
        assert_eq!(first["document_date"], "2027-01-01");
        assert_eq!(first["due_date"], "2027-01-05");
        assert_eq!(body["rows"][4]["contact"], Value::Null);

        let buckets: Vec<(String, i64, i64)> = body["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                (
                    b["key"].as_str().unwrap().to_owned(),
                    b["amount"].as_i64().unwrap(),
                    b["items"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            buckets,
            vec![
                ("not_due".to_owned(), 5_000, 1),
                ("d1_30".to_owned(), 1_000, 1),
                ("d31_60".to_owned(), 2_000, 1),
                ("d61_90".to_owned(), 3_000, 1),
                ("over_90".to_owned(), 4_000, 1),
                ("no_due_date".to_owned(), 6_000, 1),
            ]
        );
        assert_eq!(body["buckets"][0]["label"], "Por vencer");
        assert_eq!(body["total"], 21_000);
        assert_eq!(
            body["total"],
            ledger(&app, SystemAccount::AccountsReceivable, "2027-04-15").await
        );

        let contacts: Vec<(String, i64)> = body["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["contact"].as_str().unwrap().to_owned(),
                    c["total"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            contacts,
            vec![
                ("Beta".to_owned(), 3_000),
                ("alfa".to_owned(), 13_000),
                ("Sin contacto".to_owned(), 5_000),
            ],
            "{}",
            app.engine
        );
        let alfa_row = &body["contacts"][1];
        assert_eq!(alfa_row["contact_id"], alfa);
        let alfa_buckets: Vec<i64> = alfa_row["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["amount"].as_i64().unwrap())
            .collect();
        assert_eq!(alfa_buckets, vec![0, 0, 0, 3_000, 4_000, 6_000]);
        assert_eq!(body["contacts"][2]["contact_id"], Value::Null);

        let earlier = report(&app, &token, "receivables", "as_of=2027-01-31").await;
        let earlier_buckets: Vec<String> = earlier["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["bucket"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            earlier_buckets,
            vec![
                "d1_30",
                "not_due",
                "not_due",
                "not_due",
                "not_due",
                "no_due_date"
            ]
        );
        let english = report(&app, &token, "receivables", "lang=en").await;
        assert_eq!(english["buckets"][0]["label"], "Not due");
        assert_eq!(english["contacts"][2]["contact"], "No contact");
    }
}

#[tokio::test]
async fn receivables_total_equals_ledger_at_month_end() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let sale = sell_on_credit(
            &app,
            &token,
            "2027-01-20",
            Some("2027-02-19"),
            None,
            json!([taxed(&repair, "1", 10_000)]),
        )
        .await;
        let undone = sell_on_credit(
            &app,
            &token,
            "2027-01-25",
            None,
            None,
            json!([line(&repair, "1", 7_000)]),
        )
        .await;
        close(&app, &token, "2027-01-31").await;
        let item = open_item(&app, &token, "receivable", &sale).await;
        settle(
            &app,
            &token,
            "/collections",
            "2027-02-10",
            &bank,
            &item,
            5_000,
        )
        .await;
        cancel(&app, &token, &undone, "2027-02-15").await;

        for (query, on, expected) in [
            ("period=month&year=2027&month=1", "2027-01-31", 18_600),
            ("period=month&year=2027&month=2", "2027-02-28", 6_600),
            ("as_of=2027-02-12", "2027-02-12", 13_600),
        ] {
            let body = report(&app, &token, "receivables", query).await;
            assert_eq!(body["as_of"], on, "{} {query}", app.engine);
            assert_eq!(body["total"], expected, "{} {query}", app.engine);
            assert_eq!(
                body["total"],
                ledger(&app, SystemAccount::AccountsReceivable, on).await,
                "{} {query}",
                app.engine
            );
        }
        let february = report(
            &app,
            &token,
            "receivables",
            "period=month&year=2027&month=2",
        )
        .await;
        assert_eq!(february["rows"][0]["outstanding"], 6_600);
        assert_eq!(february["rows"][0]["bucket"], "d1_30");
        assert_eq!(february["rows"][0]["days_overdue"], 9);
    }
}

#[tokio::test]
async fn payables_total_equals_minus_ledger() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let cable = goods(&app, &token, "Cable", None).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let supplier = contact(&app, &token, "Proveedor", "supplier").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let body = json!({
            "date": "2027-01-10",
            "currency": "MXN",
            "contact_id": supplier,
            "payment": { "type": "credit", "due_date": "2027-02-09" },
            "lines": [taxed(&cable, "10", 1_000)],
        });
        let purchase = created(&app, "/purchases", &token, "operation", &body).await;
        let expense = json!({
            "date": "2027-01-15",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{
                "category_id": rent, "description": "Rent", "subtotal": 4_000, "tax": "exempt",
            }],
        });
        created(&app, "/expenses", &token, "operation", &expense).await;
        let item = open_item(&app, &token, "payable", &purchase).await;
        settle(&app, &token, "/payments", "2027-02-05", &bank, &item, 6_000).await;

        for (query, on, expected) in [
            ("period=month&year=2027&month=1", "2027-01-31", 15_600),
            ("period=month&year=2027&month=2", "2027-02-28", 9_600),
        ] {
            let body = report(&app, &token, "payables", query).await;
            assert_eq!(body["total"], expected, "{} {query}", app.engine);
            assert_eq!(
                body["total"],
                -ledger(&app, SystemAccount::AccountsPayable, on).await,
                "{} {query}",
                app.engine
            );
        }
        let february = report(&app, &token, "payables", "period=month&year=2027&month=2").await;
        let proveedor = find(&february["rows"], "contact", "Proveedor");
        assert_eq!(proveedor["outstanding"], 5_600);
        assert_eq!(proveedor["bucket"], "d1_30");
        assert_eq!(proveedor["days_overdue"], 19);
        assert_eq!(
            amounts(&february["buckets"], "key")
                .into_iter()
                .filter(|(_, amount)| *amount != 0)
                .collect::<Vec<_>>(),
            vec![
                ("d1_30".to_owned(), 5_600),
                ("no_due_date".to_owned(), 4_000)
            ]
        );
    }
}

#[tokio::test]
async fn money_report_opening_plus_flows_equals_closing() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let dollars = account(&app, &token, "Dólares", "USD").await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let contribution =
            json!({ "date": "2027-02-10", "money_account_id": bank, "amount": 500_000 });
        created(
            &app,
            "/owner-contributions",
            &token,
            "operation",
            &contribution,
        )
        .await;
        let february = sell_cash(
            &app,
            &token,
            "2027-02-20",
            &bank,
            json!([line(&repair, "1", 4_000)]),
        )
        .await;
        close(&app, &token, "2027-02-28").await;
        sell_cash(
            &app,
            &token,
            "2027-03-05",
            &bank,
            json!([line(&repair, "1", 10_000)]),
        )
        .await;
        let expense = json!({
            "date": "2027-03-10",
            "currency": "MXN",
            "payment": { "type": "cash", "money_account_id": bank },
            "lines": [{
                "category_id": rent, "description": "Rent", "subtotal": 3_000, "tax": "exempt",
            }],
        });
        created(&app, "/expenses", &token, "operation", &expense).await;
        let transfer = json!({
            "date": "2027-03-12",
            "from_account_id": bank,
            "to_account_id": dollars,
            "amount_sent": 175_000,
            "amount_received": 10_000,
        });
        created(&app, "/transfers", &token, "operation", &transfer).await;
        let undone = sell_cash(
            &app,
            &token,
            "2027-03-20",
            &bank,
            json!([line(&repair, "1", 5_000)]),
        )
        .await;
        cancel(&app, &token, &undone, "2027-03-25").await;
        cancel(&app, &token, &february, "2027-03-25").await;
        let later = json!({ "date": "2027-04-02", "money_account_id": bank, "amount": 1_000 });
        created(&app, "/owner-contributions", &token, "operation", &later).await;

        let body = report(
            &app,
            &token,
            "money-accounts",
            "period=month&year=2027&month=3",
        )
        .await;
        assert_eq!(body["period"]["from"], "2027-03-01", "{}", app.engine);
        assert_eq!(body["movements_truncated"], false);
        let banco = find(&body["accounts"], "name", "Banco");
        assert_eq!(banco["id"], bank);
        assert_eq!(banco["currency"], "MXN");
        assert_eq!(banco["opening"], 504_000, "{}", app.engine);
        assert_eq!(banco["inflows"], 15_000, "{}", app.engine);
        assert_eq!(banco["outflows"], 187_000, "{}", app.engine);
        assert_eq!(banco["closing"], 332_000, "{}", app.engine);
        assert_eq!(banco["closing_base"], 332_000);
        assert_eq!(banco["movements_truncated"], false);
        let movements: Vec<(String, String, i64)> = banco["movements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["date"].as_str().unwrap().to_owned(),
                    m["kind"].as_str().unwrap().to_owned(),
                    m["amount"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            movements,
            vec![
                ("2027-03-05".to_owned(), "sale".to_owned(), 10_000),
                ("2027-03-10".to_owned(), "expense".to_owned(), -3_000),
                ("2027-03-12".to_owned(), "transfer".to_owned(), -175_000),
                ("2027-03-20".to_owned(), "sale".to_owned(), 5_000),
                ("2027-03-20".to_owned(), "cancellation".to_owned(), -5_000),
                ("2027-03-25".to_owned(), "cancellation".to_owned(), -4_000),
            ],
            "{}",
            app.engine
        );
        let usd = find(&body["accounts"], "name", "Dólares");
        assert_eq!(usd["currency"], "USD");
        assert_eq!(usd["opening"], 0);
        assert_eq!(usd["inflows"], 10_000);
        assert_eq!(usd["outflows"], 0);
        assert_eq!(usd["closing"], 10_000);
        assert_eq!(usd["closing_base"], 175_000);
        assert_eq!(usd["movements"][0]["amount_base"], 175_000);
        for row in body["accounts"].as_array().unwrap() {
            assert_eq!(
                row["opening"].as_i64().unwrap() + row["inflows"].as_i64().unwrap()
                    - row["outflows"].as_i64().unwrap(),
                row["closing"].as_i64().unwrap(),
                "{} {row}",
                app.engine
            );
        }
        let april = report(&app, &token, "money-accounts", "").await;
        assert_eq!(
            find(&april["accounts"], "name", "Banco")["opening"],
            332_000
        );
        assert_eq!(
            find(&april["accounts"], "name", "Banco")["closing"],
            333_000
        );

        let march = DateRange::new(date("2027-03-01"), date("2027-03-31")).unwrap();
        let mut reader = app.store().read_snapshot().await.unwrap();
        let cut = money_accounts(reader.as_mut(), march, date("2027-03-31"), 2)
            .await
            .unwrap();
        drop(reader);
        assert!(cut.truncated, "{}", app.engine);
        let shown: usize = cut.accounts.iter().map(|a| a.movements.len()).sum();
        assert_eq!(shown, 2);
        let cut_bank = cut
            .accounts
            .iter()
            .find(|a| a.id.to_string() == bank)
            .unwrap();
        assert_eq!(
            (
                cut_bank.opening,
                cut_bank.inflows,
                cut_bank.outflows,
                cut_bank.closing
            ),
            (504_000, 15_000, 187_000, 332_000),
            "{}",
            app.engine
        );
    }
}

async fn package_cells(app: &TestApp, query: &str, section: &str, table: &str) -> Vec<Vec<String>> {
    let state = AppState {
        store: app.store().clone(),
        fx: None,
        clock: Arc::new(FixedClock(today())),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    };
    let request: ReportQuery = serde_urlencoded::from_str(query).unwrap();
    let document = pdf_document(&state, Template::Package, request)
        .await
        .unwrap();
    let table = &document.data["sections"][section][table];
    table["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| serde_json::from_value(row["cells"].clone()).unwrap())
        .collect()
}

async fn package_title(app: &TestApp, query: &str, section: &str, table: &str) -> String {
    let state = AppState {
        store: app.store().clone(),
        fx: None,
        clock: Arc::new(FixedClock(today())),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    };
    let request: ReportQuery = serde_urlencoded::from_str(query).unwrap();
    let document = pdf_document(&state, Template::Package, request)
        .await
        .unwrap();
    document.data["sections"][section][table]["title"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn money_at(app: &TestApp, bank: &str, on: &str) -> i64 {
    let account = AccountRef::Money(bank.parse().unwrap());
    app.store()
        .account_balance(&account, date(on))
        .await
        .unwrap()
}

#[tokio::test]
async fn money_and_vat_pending_are_cut_at_as_of() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let customer = contact(&app, &token, "Cliente", "customer").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let contribution =
            json!({ "date": "2027-04-02", "money_account_id": bank, "amount": 500_000 });
        created(
            &app,
            "/owner-contributions",
            &token,
            "operation",
            &contribution,
        )
        .await;
        let credit = sell_on_credit(
            &app,
            &token,
            "2027-04-05",
            None,
            Some(&customer),
            json!([taxed(&repair, "1", 10_000)]),
        )
        .await;
        let item = open_item(&app, &token, "receivable", &credit).await;
        sell_cash(
            &app,
            &token,
            "2027-04-08",
            &bank,
            json!([line(&repair, "1", 2_000)]),
        )
        .await;
        settle(
            &app,
            &token,
            "/collections",
            "2027-04-25",
            &bank,
            &item,
            11_600,
        )
        .await;
        sell_cash(
            &app,
            &token,
            "2027-04-20",
            &bank,
            json!([line(&repair, "1", 7_000)]),
        )
        .await;

        let today_balance = money_at(&app, &bank, "2027-04-15").await;
        assert_eq!(today_balance, 502_000, "{}", app.engine);
        for query in ["", "period=month&year=2027&month=4"] {
            let body = report(&app, &token, "money-accounts", query).await;
            assert_eq!(body["as_of"], "2027-04-15", "{} {query}", app.engine);
            let banco = find(&body["accounts"], "name", "Banco");
            assert_eq!(banco["opening"], 0, "{} {query}", app.engine);
            assert_eq!(banco["inflows"], 502_000, "{} {query}", app.engine);
            assert_eq!(banco["outflows"], 0, "{} {query}", app.engine);
            assert_eq!(banco["closing"], today_balance, "{} {query}", app.engine);
            assert_eq!(
                banco["closing_base"], today_balance,
                "{} {query}",
                app.engine
            );
            let dates: Vec<&str> = banco["movements"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["date"].as_str().unwrap())
                .collect();
            assert_eq!(
                dates,
                ["2027-04-02", "2027-04-08"],
                "{} {query}",
                app.engine
            );
        }
        let earlier = report(
            &app,
            &token,
            "money-accounts",
            "period=month&year=2027&month=4&as_of=2027-04-05",
        )
        .await;
        assert_eq!(earlier["as_of"], "2027-04-05", "{}", app.engine);
        let banco = find(&earlier["accounts"], "name", "Banco");
        assert_eq!(banco["closing"], money_at(&app, &bank, "2027-04-05").await);
        assert_eq!(banco["closing"], 500_000, "{}", app.engine);
        assert_eq!(banco["movements"].as_array().unwrap().len(), 1);
        let future = report(
            &app,
            &token,
            "money-accounts",
            "period=month&year=2027&month=5",
        )
        .await;
        assert_eq!(future["as_of"], "2027-04-15", "{}", app.engine);
        let banco = find(&future["accounts"], "name", "Banco");
        assert_eq!(banco["opening"], today_balance, "{}", app.engine);
        assert_eq!(banco["inflows"], 0, "{}", app.engine);
        assert_eq!(banco["outflows"], 0, "{}", app.engine);
        assert_eq!(banco["closing"], today_balance, "{}", app.engine);
        assert!(banco["movements"].as_array().unwrap().is_empty());

        let april = "period=month&year=2027&month=4";
        let vat = report(&app, &token, "vat", april).await;
        assert_eq!(vat["output_pending"], 1_600, "{}", app.engine);
        assert_eq!(
            vat["output_pending"],
            -ledger(&app, SystemAccount::VatOutputPending, "2027-04-15").await,
            "{}",
            app.engine
        );
        assert_eq!(
            vat["input_pending"],
            ledger(&app, SystemAccount::VatInputPending, "2027-04-15").await,
            "{}",
            app.engine
        );
        let receivables = report(&app, &token, "receivables", april).await;
        assert_eq!(receivables["total"], 11_600, "{}", app.engine);

        let balances = package_cells(&app, april, "money_accounts", "balances").await;
        let banco = balances.iter().find(|cells| cells[0] == "Banco").unwrap();
        assert_eq!(banco[5], "$5,020.00", "{}", app.engine);
        assert_eq!(
            package_title(&app, april, "money_accounts", "balances").await,
            "Saldos al 15 de abril de 2027"
        );
        let pending = package_cells(&app, april, "vat", "pending").await;
        assert_eq!(pending[0][1], "$16.00", "{}", app.engine);
        assert_eq!(
            package_title(&app, april, "vat", "pending").await,
            "Pendiente al 15 de abril de 2027"
        );
    }
}

#[tokio::test]
async fn fixed_assets_report_projects_unposted_months() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        for (date, name, category, subtotal, rate) in [
            ("2027-01-10", "Desk", "furniture", 1_200_000, None),
            ("2027-01-20", "Laptop", "computer", 2_400_000, None),
            ("2026-01-10", "Printer", "computer", 120_000, Some(10_000)),
        ] {
            let mut body = json!({
                "date": date,
                "currency": "MXN",
                "payment": { "type": "credit" },
                "name": name,
                "category": category,
                "subtotal": subtotal,
                "tax": "exempt",
                "in_service_date": date,
            });
            if let Some(rate) = rate {
                body["annual_rate_bp"] = json!(rate);
            }
            created(&app, "/fixed-assets", &token, "operation", &body).await;
        }
        close(&app, &token, "2027-02-28").await;
        let (_, assets) = get(&app, "/fixed-assets", &token).await;
        let laptop = id(find(&assets["fixed_assets"], "name", "Laptop"));
        let (status, disposal) = post(
            &app,
            &format!("/fixed-assets/{laptop}/disposal"),
            &token,
            &json!({ "date": "2027-03-15" }),
        )
        .await;
        assert_eq!(status, 201, "{}: {disposal}", app.engine);

        let rows_of = |body: &Value| -> Vec<(String, i64, i64, i64, String)> {
            body["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    (
                        r["name"].as_str().unwrap().to_owned(),
                        r["accumulated"].as_i64().unwrap(),
                        r["book_value"].as_i64().unwrap(),
                        r["depreciation_in_period"].as_i64().unwrap(),
                        r["status"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        let now = report(&app, &token, "fixed-assets", "").await;
        assert_eq!(now["as_of"], "2027-04-15", "{}", app.engine);
        assert_eq!(
            rows_of(&now),
            vec![
                (
                    "Desk".to_owned(),
                    20_000,
                    1_180_000,
                    10_000,
                    "active".to_owned()
                ),
                (
                    "Laptop".to_owned(),
                    60_000,
                    2_340_000,
                    0,
                    "disposed".to_owned()
                ),
                (
                    "Printer".to_owned(),
                    120_000,
                    0,
                    0,
                    "fully_depreciated".to_owned()
                ),
            ],
            "{}",
            app.engine
        );
        let desk = find(&now["rows"], "name", "Desk");
        assert_eq!(desk["category"], "furniture");
        assert_eq!(desk["acquired_on"], "2027-01-10");
        assert_eq!(desk["cost"], 1_200_000);
        assert_eq!(desk["status_label"], "Activo");
        let statement = report(
            &app,
            &token,
            "income-statement",
            "period=month&year=2027&month=4",
        )
        .await;
        assert_eq!(
            statement["statement"]["operating_expenses"]["lines"][0]["amount"],
            10_000
        );

        let march = report(
            &app,
            &token,
            "fixed-assets",
            "period=month&year=2027&month=3",
        )
        .await;
        assert_eq!(
            rows_of(&march),
            vec![
                (
                    "Desk".to_owned(),
                    20_000,
                    1_180_000,
                    10_000,
                    "active".to_owned()
                ),
                (
                    "Laptop".to_owned(),
                    60_000,
                    2_340_000,
                    0,
                    "disposed".to_owned()
                ),
                (
                    "Printer".to_owned(),
                    120_000,
                    0,
                    0,
                    "fully_depreciated".to_owned()
                ),
            ],
            "{}",
            app.engine
        );
        let february = report(
            &app,
            &token,
            "fixed-assets",
            "period=month&year=2027&month=2",
        )
        .await;
        assert_eq!(
            rows_of(&february),
            vec![
                (
                    "Desk".to_owned(),
                    10_000,
                    1_190_000,
                    10_000,
                    "active".to_owned()
                ),
                (
                    "Laptop".to_owned(),
                    60_000,
                    2_340_000,
                    60_000,
                    "active".to_owned()
                ),
                (
                    "Printer".to_owned(),
                    120_000,
                    0,
                    0,
                    "fully_depreciated".to_owned()
                ),
            ],
            "{}",
            app.engine
        );
        let quarter = report(
            &app,
            &token,
            "fixed-assets",
            "period=quarter&year=2027&quarter=1",
        )
        .await;
        let quarter_statement = report(
            &app,
            &token,
            "income-statement",
            "period=quarter&year=2027&quarter=1",
        )
        .await;
        let total: i64 = quarter["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["depreciation_in_period"].as_i64().unwrap())
            .sum();
        let depreciation_line = quarter_statement["statement"]["operating_expenses"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["key"] == "depreciation")
            .unwrap()["amount"]
            .as_i64()
            .unwrap();
        assert_eq!(total, depreciation_line, "{}", app.engine);
        assert_eq!(total, 20_000 + 60_000 + 10_000);
        let before = report(&app, &token, "fixed-assets", "as_of=2027-01-15").await;
        assert_eq!(
            rows_of(&before),
            vec![
                ("Desk".to_owned(), 0, 1_200_000, 0, "active".to_owned()),
                (
                    "Printer".to_owned(),
                    110_000,
                    10_000,
                    10_000,
                    "active".to_owned()
                ),
            ],
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn balance_reports_take_an_optional_period_and_refuse_bad_queries() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    for name in [
        "inventory",
        "receivables",
        "payables",
        "money-accounts",
        "fixed-assets",
    ] {
        let body = report(&app, &token, name, "").await;
        assert!(body.is_object(), "{name}");
        for query in [
            "year=2027",
            "period=month&year=2027",
            "as_of=2027-02-30",
            "period=month&year=2027&month=3&as_of=2027-04-01",
            "period=month&year=2027&month=3&as_of=2027-02-28",
            "page=1",
        ] {
            let response = get(&app, &format!("/reports/{name}?{query}"), &token).await;
            assert_error(&app, response, 422, "validation_error");
        }
    }
    let viewer = app.viewer_token().await;
    assert_eq!(get(&app, "/reports/fixed-assets", &viewer).await.0, 200);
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
        ("inventory", "InventoryReport"),
        ("receivables", "OpenItemsReport"),
        ("payables", "OpenItemsReport"),
        ("money-accounts", "MoneyAccountsReport"),
        ("fixed-assets", "FixedAssetsReport"),
    ] {
        let operation = &document["paths"][format!("/api/v1/reports/{path}")]["get"];
        assert_eq!(operation["tags"], json!(["reports"]), "{path}");
        assert!(
            operation["responses"]["422"]["description"]
                .as_str()
                .unwrap()
                .contains("validation_error"),
            "{path}"
        );
        assert!(
            document["components"]["schemas"][schema].is_object(),
            "{schema}"
        );
    }
}
