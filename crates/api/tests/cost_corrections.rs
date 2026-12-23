mod common;

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use common::bakery::{add, input};
use common::{
    TestApp, assert_error, cancel, cancelled, consumptions, created, engines_at, get, net,
    operation_id, operations, post, product, stock,
};
use gridflow_core::{AccountRef, SystemAccount};
use serde_json::{Value, json};
use uuid::Uuid;

const PATH: &str = "/opening/cost-corrections";
const AT_DATE: &str = "insufficient_stock_at_date";
const REPORTS: [&str; 9] = [
    "income-statement",
    "expenses",
    "sales",
    "vat",
    "inventory",
    "receivables",
    "payables",
    "money-accounts",
    "fixed-assets",
];

struct Books {
    app: TestApp,
    token: String,
    flour: String,
    phone: String,
    opening: Value,
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

async fn all_books(flour_cost: i64) -> Vec<Books> {
    let mut all = Vec::new();
    for app in engines_at(day("2027-12-31")).await {
        let token = app.owner_token().await;
        let flour = add(&app, &token, "Flour", "raw_material", "kg").await;
        let phone = product(&app, &token, "Phone", true).await;
        let body = json!({
            "date": "2027-01-01",
            "inventory": [
                { "product_id": flour, "quantity": "10", "cost_base": flour_cost },
                {
                    "product_id": phone, "quantity": "2", "cost_base": 5_000,
                    "serials": [
                        { "serial": "A", "cost_base": 0 },
                        { "serial": "B", "cost_base": 5_000 },
                    ],
                },
            ],
            "assets": [{
                "name": "Oven", "category": "machinery", "cost_base": 1_200_000,
                "in_service_date": "2026-12-01", "accumulated_base": 0,
            }],
        });
        let opening = created(&app, "/opening", &token, "operation", &body).await;
        all.push(Books {
            app,
            token,
            flour,
            phone,
            opening,
        });
    }
    all
}

fn flour_line(cost: i64) -> Value {
    json!({ "opening_line_no": 0, "cost_base": cost })
}

fn unit_line(serial: &str, cost: i64) -> Value {
    json!({ "opening_line_no": 1, "serial": serial, "cost_base": cost })
}

fn correction(date: &str, lines: &[Value]) -> Value {
    json!({ "date": date, "lines": lines })
}

fn sale(product_id: &str, date: &str, quantity: &str, serials: Option<&[&str]>) -> Value {
    let mut line = json!({
        "product_id": product_id, "quantity": quantity, "unit_price": 3_000, "tax": "exempt",
    });
    if let Some(serials) = serials {
        line["serials"] = json!(serials);
    }
    json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" }, "lines": [line],
    })
}

impl Books {
    async fn record(&self, path: &str, body: &Value) -> Value {
        created(&self.app, path, &self.token, "operation", body).await
    }

    async fn correct(&self, date: &str, line: Value) -> Value {
        self.record(PATH, &correction(date, &[line])).await
    }

    async fn sell(&self, date: &str, quantity: &str) -> Value {
        self.record("/sales", &sale(&self.flour, date, quantity, None))
            .await
    }

    async fn sell_unit(&self, date: &str, serial: &str) -> Value {
        self.record("/sales", &sale(&self.phone, date, "1", Some(&[serial])))
            .await
    }

    async fn refused(&self, path: &str, body: &Value, code: &str) -> Value {
        let before = operations(&self.app, &self.token).await;
        let (status, answer) = post(&self.app, path, &self.token, body).await;
        let expected = if code == "validation_error" { 422 } else { 409 };
        assert_error(&self.app, (status, answer.clone()), expected, code);
        assert_eq!(operations(&self.app, &self.token).await, before);
        answer
    }

    async fn cancel_refused(&self, operation: &Value, date: &str, code: &str) {
        let answer = cancel(&self.app, &self.token, operation, date).await;
        assert_error(&self.app, answer, 409, code);
    }

    async fn undo(&self, operation: &Value, date: &str) {
        cancelled(&self.app, &self.token, operation, date).await;
    }

    async fn close(&self, through: &str) {
        let body = json!({ "through": through });
        let (status, answer) = post(&self.app, "/periods/close", &self.token, &body).await;
        assert_eq!(status, 200, "{}: {answer}", self.app.engine);
    }

    async fn flour_left(&self) -> (String, i64) {
        stock(&self.app, &self.token, &self.flour).await
    }

    async fn unit_cost(&self, serial: &str) -> i64 {
        let phone = Uuid::parse_str(&self.phone).unwrap();
        let mut tx = self.app.store().begin().await.unwrap();
        let units = tx.serial_items(phone, &[serial.to_owned()]).await.unwrap();
        units[0].cost
    }

    async fn flour_on(&self, on: &str) -> (i64, i64) {
        let flour = Uuid::parse_str(&self.flour).unwrap();
        let mut reader = self.app.store().read_snapshot().await.unwrap();
        let rows = reader.stock_at(day(on)).await.unwrap();
        rows.iter()
            .find(|row| row.product_id == flour)
            .map_or((0, 0), |row| (row.on_hand.milli(), row.value_base))
    }

    async fn check_every_day(&self) {
        let engine = self.app.engine;
        let store = self.app.store();
        let account = AccountRef::System(SystemAccount::Inventory);
        let days = day("2027-01-01")
            .iter_days()
            .take_while(|on| *on <= day("2027-04-01"))
            .chain([day("2027-12-31")]);
        let mut reader = store.read_snapshot().await.unwrap();
        for on in days {
            let rows = reader.stock_at(on).await.unwrap();
            let total: i64 = rows.iter().map(|row| row.value_base).sum();
            let booked = store.account_balance(&account, on).await.unwrap();
            assert_eq!(total, booked, "{engine}: {on}");
            for row in rows {
                assert!(row.value_base >= 0, "{engine}: {on}: {row:?}");
                assert!(row.on_hand.is_positive(), "{engine}: {on}: {row:?}");
            }
        }
    }
}

#[tokio::test]
async fn corrects_only_what_is_left() {
    for books in all_books(0).await {
        let sold = books.sell("2027-01-10", "4").await;
        let mut body = correction("2027-01-10", &[flour_line(18_000)]);
        body["memo"] = json!("Real price of the flour");
        let corrected = books.record(PATH, &body).await;

        assert_eq!(corrected["kind"], "cost_correction");
        assert_eq!(corrected["related_id"], books.opening["id"]);
        assert_eq!(corrected["memo"], "Real price of the flour");
        let entry: Vec<(&str, i64, i64)> = corrected["entry"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| {
                (
                    line["account"].as_str().unwrap(),
                    line["debit"].as_i64().unwrap(),
                    line["credit"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            entry,
            [
                ("inventory", 10_800, 0),
                ("opening_balance_equity", 0, 10_800)
            ]
        );
        let line = &corrected["lines"][0];
        assert_eq!(line["product_id"], books.flour);
        assert_eq!(line["quantity"], "6");
        assert_eq!(line["total"], 10_800);
        assert_eq!(line["cost_base"], 10_800);
        assert_eq!(books.flour_left().await, ("6".to_owned(), 10_800));
        let costs = consumptions(&books.app, &sold).await;
        assert_eq!(costs, [(0, "4".to_owned(), 0)]);
        let mut tx = books.app.store().begin().await.unwrap();
        let layers = tx
            .layers_for_operation(operation_id(&books.opening))
            .await
            .unwrap();
        assert_eq!(
            (layers[0].cost_in, layers[0].cost_remaining),
            (10_800, 10_800)
        );
        drop(tx);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn the_opening_shows_what_is_left_of_it() {
    for books in all_books(1_000).await {
        assert!(books.opening.get("stock_left").is_none());
        books.sell("2027-01-10", "4").await;
        books.sell_unit("2027-01-10", "B").await;
        books.correct("2027-01-10", flour_line(18_000)).await;
        books.correct("2027-01-10", unit_line("A", 700)).await;
        let path = format!("/operations/{}", books.opening["id"].as_str().unwrap());
        let (_, answer) = get(&books.app, &path, &books.token).await;
        assert_eq!(
            answer["operation"]["stock_left"],
            json!([
                { "line_no": 0, "quantity": "6", "loaded_base": 1_000, "cost_base": 10_800 },
                { "line_no": 1, "serial": "A", "quantity": "1", "loaded_base": 0, "cost_base": 700 },
            ])
        );

        books.sell("2027-01-11", "6").await;
        books.sell_unit("2027-01-11", "A").await;
        let (_, answer) = get(&books.app, &path, &books.token).await;
        assert!(answer["operation"].get("stock_left").is_none());
    }
}

#[tokio::test]
async fn next_sale_uses_the_new_cost() {
    for books in all_books(0).await {
        books.sell("2027-01-10", "4").await;
        books.correct("2027-01-11", flour_line(18_000)).await;
        let sold = books.sell("2027-01-11", "1").await;
        assert_eq!(net(&sold, "cost_of_sales"), 1_800);
        assert_eq!(books.flour_left().await, ("5".to_owned(), 9_000));
    }
}

async fn january(books: &Books) -> Vec<String> {
    let mut found = Vec::new();
    for report in REPORTS {
        let path = format!("/api/v1/reports/{report}?period=month&year=2027&month=1");
        let request = books.app.client.get(books.app.url(&path));
        let response = request.bearer_auth(&books.token).send().await.unwrap();
        assert_eq!(response.status(), 200, "{report}");
        found.push(response.text().await.unwrap());
    }
    found
}

#[tokio::test]
async fn closed_months_do_not_change() {
    for books in all_books(0).await {
        books.sell("2027-01-10", "4").await;
        books.close("2027-01-31").await;
        let before = january(&books).await;
        let late = correction("2027-01-31", &[flour_line(18_000)]);
        books.refused(PATH, &late, "period_closed").await;
        let lines = [
            flour_line(18_000),
            unit_line("A", 700),
            unit_line("B", 4_000),
        ];
        books.record(PATH, &correction("2027-02-01", &lines)).await;
        assert_eq!(january(&books).await, before, "{}", books.app.engine);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn lowering_a_cost_works() {
    for books in all_books(10_001).await {
        books.sell("2027-01-05", "7").await;
        assert_eq!(books.flour_left().await.1, 3_000);
        let lowered = books.correct("2027-01-10", flour_line(5)).await;
        assert_eq!(net(&lowered, "inventory"), -2_998);
        assert_eq!(net(&lowered, "opening_balance_equity"), 2_998);
        assert_eq!(books.flour_left().await, ("3".to_owned(), 2));
        books.sell("2027-01-10", "1").await;
        books.correct("2027-01-12", flour_line(1_000)).await;
        assert_eq!(books.flour_left().await, ("2".to_owned(), 200));
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn serial_unit_cost_is_corrected() {
    for books in all_books(0).await {
        let lines = [unit_line(" A ", 5_000), unit_line("B", 0)];
        let both = books.record(PATH, &correction("2027-01-10", &lines)).await;
        assert_eq!(net(&both, "inventory"), 0);
        assert_eq!(both["entry"]["lines"].as_array().unwrap().len(), 4);
        assert_eq!(both["lines"][0]["description"], "Phone (A)");
        assert_eq!(both["lines"][0]["quantity"], "1");
        assert_eq!(books.unit_cost("A").await, 5_000);
        assert_eq!(books.unit_cost("B").await, 0);
        let sold = books.sell_unit("2027-01-10", "A").await;
        assert_eq!(net(&sold, "cost_of_sales"), 5_000);
        let gone = correction("2027-01-11", &[unit_line("B", 1), unit_line("A", 1)]);
        let answer = books.refused(PATH, &gone, "layer_consumed").await;
        assert_eq!(answer["details"]["line"], 1);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn backdated_exit_cannot_use_the_raised_layer() {
    for books in all_books(0).await {
        let cake = add(&books.app, &books.token, "Cake", "finished_good", "pza").await;
        books.correct("2027-02-10", flour_line(18_000)).await;
        let shrinkage = json!({
            "date": "2027-02-09",
            "lines": [{
                "product_id": books.flour, "kind": "shrinkage", "direction": "out", "quantity": "1",
            }],
        });
        let order = json!({
            "date": "2027-02-09", "product_id": cake, "quantity": "1",
            "inputs": [input(&books.flour, "1", "kg")],
        });
        let early = sale(&books.flour, "2027-02-09", "1", None);
        for (path, body) in [
            ("/sales", &early),
            ("/inventory-adjustments", &shrinkage),
            ("/production-orders", &order),
        ] {
            let answer = books.refused(path, body, AT_DATE).await;
            assert_eq!(answer["details"]["line"], 0, "{path}");
            assert_eq!(
                answer["message"],
                "insufficient stock for Flour on 2027-02-09: 0 available"
            );
        }
        let bought = json!({
            "date": "2027-02-01", "currency": "MXN", "payment": { "type": "credit" },
            "lines": [{
                "product_id": books.flour, "quantity": "2", "unit_price": 500, "tax": "exempt",
            }],
        });
        books.record("/purchases", &bought).await;
        let next_layer = books.sell("2027-02-09", "1").await;
        assert_eq!(net(&next_layer, "cost_of_sales"), 500);
        let raised = books.sell("2027-02-10", "1").await;
        assert_eq!(net(&raised, "cost_of_sales"), 1_800);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn backdated_exit_cannot_use_a_corrected_unit() {
    for books in all_books(0).await {
        let lines = [unit_line("A", 700), unit_line("B", 100)];
        books.record(PATH, &correction("2027-02-10", &lines)).await;
        for serial in ["A", "B"] {
            let early = sale(&books.phone, "2027-02-09", "1", Some(&[serial]));
            let answer = books.refused("/sales", &early, AT_DATE).await;
            assert_eq!(answer["details"]["line"], 0);
        }
        books.sell_unit("2027-02-10", "A").await;
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn date_before_the_last_use_is_refused() {
    for books in all_books(0).await {
        books.sell("2027-02-10", "4").await;
        let unit = books.sell_unit("2027-01-10", "B").await;
        books.close("2027-01-31").await;
        books.undo(&unit, "2027-02-15").await;
        let lines = [unit_line("A", 1), flour_line(18_000)];
        let early = correction("2027-02-09", &lines);
        let answer = books.refused(PATH, &early, AT_DATE).await;
        assert_eq!(answer["details"]["line"], 1);
        let early = correction("2027-02-14", &[unit_line("B", 1)]);
        let answer = books
            .refused(PATH, &early, "serial_unavailable_at_date")
            .await;
        assert_eq!(answer["details"]["line"], 0);
        books.correct("2027-02-10", flour_line(18_000)).await;
        books.correct("2027-02-15", unit_line("B", 1)).await;
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn date_before_the_last_correction_is_refused() {
    for books in all_books(0).await {
        for (line, lowered) in [
            (flour_line(18_000), flour_line(0)),
            (unit_line("A", 900), unit_line("A", 0)),
        ] {
            books.correct("2027-02-10", line).await;
            let early = correction("2027-02-09", std::slice::from_ref(&lowered));
            let answer = books.refused(PATH, &early, AT_DATE).await;
            assert_eq!(answer["details"]["line"], 0);
            let same_day = books.correct("2027-02-10", lowered).await;
            books.undo(&same_day, "2027-02-10").await;
        }
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn a_cancelled_correction_still_counts_on_the_days_it_was_in_force() {
    for books in all_books(10_000).await {
        let lines = [flour_line(0), unit_line("B", 0)];
        let lowered = books.record(PATH, &correction("2027-01-10", &lines)).await;
        books.close("2027-01-31").await;
        books.undo(&lowered, "2027-02-20").await;
        let goods = sale(&books.flour, "2027-02-19", "1", None);
        let unit = sale(&books.phone, "2027-02-19", "1", Some(&["B"]));
        for body in [goods, unit] {
            books.refused("/sales", &body, AT_DATE).await;
        }
        let early = correction("2027-02-19", &[flour_line(1)]);
        books.refused(PATH, &early, AT_DATE).await;
        books
            .cancel_refused(&books.opening, "2027-02-19", AT_DATE)
            .await;
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn backdated_exit_cannot_use_the_lowered_layer() {
    for books in all_books(10_000).await {
        books.correct("2027-03-10", flour_line(4_000)).await;
        for (date, quantity) in [("2027-02-01", "10"), ("2027-03-09", "1")] {
            let early = sale(&books.flour, date, quantity, None);
            let answer = books.refused("/sales", &early, AT_DATE).await;
            assert_eq!(answer["details"]["line"], 0);
        }
        books.close("2027-02-28").await;
        assert_eq!(books.flour_on("2027-02-28").await, (10_000, 10_000));
        let bought = json!({
            "date": "2027-03-01", "currency": "MXN", "payment": { "type": "credit" },
            "lines": [{
                "product_id": books.flour, "quantity": "2", "unit_price": 500, "tax": "exempt",
            }],
        });
        books.record("/purchases", &bought).await;
        let next_layer = books.sell("2027-03-09", "2").await;
        assert_eq!(net(&next_layer, "cost_of_sales"), 1_000);
        let sold = books.sell("2027-03-10", "10").await;
        assert_eq!(net(&sold, "cost_of_sales"), 4_000);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn goods_that_came_back_at_another_cost_are_not_repriced() {
    for (later, gap, there) in [
        (("2027-02-25", "3"), ("2027-02-10", "5"), (5_000, 1_500)),
        (("2027-02-25", "4"), ("2027-02-10", "5"), (5_000, 1_500)),
        (("2027-03-25", "1"), ("2027-02-21", "9"), (9_000, 1_500)),
    ] {
        for books in all_books(0).await {
            let cheap = books.sell("2027-01-05", "4").await;
            books.correct("2027-01-06", flour_line(3_000)).await;
            let dear = books.sell("2027-01-10", "1").await;
            assert_eq!(net(&dear, "cost_of_sales"), 300);
            books.close("2027-01-31").await;
            books.undo(&cheap, "2027-02-20").await;
            books.undo(&dear, "2027-03-20").await;
            books.sell(later.0, later.1).await;
            assert_eq!(books.flour_on(gap.0).await, there);
            let body = sale(&books.flour, gap.0, gap.1, None);
            let answer = books.refused("/sales", &body, AT_DATE).await;
            assert_eq!(answer["details"]["line"], 0);
            assert_eq!(books.flour_on(gap.0).await, there);
            let (left, value) = books.flour_left().await;
            let last = books.sell("2027-03-25", &left).await;
            assert_eq!(net(&last, "cost_of_sales"), value);
            books.check_every_day().await;
        }
    }
}

#[tokio::test]
async fn an_exit_while_goods_of_a_corrected_layer_are_away_takes_the_free_ones() {
    for books in all_books(0).await {
        books.correct("2027-01-06", flour_line(18_000)).await;
        let used = books.sell("2027-01-10", "4").await;
        books.close("2027-01-31").await;
        books.undo(&used, "2027-03-20").await;
        let gap = sale(&books.flour, "2027-02-10", "7", None);
        books.refused("/sales", &gap, AT_DATE).await;
        let gap = books.sell("2027-02-10", "6").await;
        assert_eq!(net(&gap, "cost_of_sales"), 10_800);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn cancel_restores_the_cost_and_is_refused_after_use() {
    for books in all_books(10_000).await {
        let lines = [flour_line(18_000), unit_line("A", 700)];
        let body = correction("2027-01-10", &lines);
        let first = books.record(PATH, &body).await;
        books.undo(&first, "2027-01-10").await;
        assert_eq!(books.flour_left().await, ("10".to_owned(), 10_000));
        assert_eq!(books.unit_cost("A").await, 0);

        let goods = books.correct("2027-01-10", flour_line(18_000)).await;
        let unit = books.correct("2027-01-10", unit_line("A", 700)).await;
        let sold = books.sell("2027-01-12", "1").await;
        let gone = books.sell_unit("2027-01-12", "A").await;
        for operation in [&goods, &unit] {
            books
                .cancel_refused(operation, "2027-01-20", "layer_consumed")
                .await;
        }
        books.undo(&sold, "2027-01-12").await;
        books.undo(&gone, "2027-01-12").await;
        let newer = books.correct("2027-01-15", flour_line(0)).await;
        let newest = books.correct("2027-01-16", flour_line(18_000)).await;
        books
            .cancel_refused(&goods, "2027-01-20", "layer_consumed")
            .await;
        for operation in [&newest, &newer, &goods, &unit] {
            books.undo(operation, "2027-01-20").await;
        }
        assert_eq!(books.flour_left().await, ("10".to_owned(), 10_000));
        assert_eq!(books.unit_cost("A").await, 0);
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn a_correction_is_not_cancelled_before_its_goods_came_back() {
    for books in all_books(0).await {
        let goods = books.correct("2027-01-10", flour_line(18_000)).await;
        let unit = books.correct("2027-01-10", unit_line("A", 700)).await;
        let sold = books.sell("2027-01-12", "4").await;
        let gone = books.sell_unit("2027-01-12", "A").await;
        books.close("2027-01-31").await;
        books.undo(&sold, "2027-02-20").await;
        books.undo(&gone, "2027-02-20").await;
        books.cancel_refused(&goods, "2027-02-19", AT_DATE).await;
        books
            .cancel_refused(&unit, "2027-02-19", "serial_unavailable_at_date")
            .await;
        books.undo(&goods, "2027-02-20").await;
        books.undo(&unit, "2027-02-20").await;
        assert_eq!(books.flour_left().await, ("10".to_owned(), 0));
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn a_return_of_a_unit_corrected_since_cannot_be_cancelled() {
    for books in all_books(0).await {
        let sold = books.sell_unit("2027-01-10", "B").await;
        let body = json!({
            "date": "2027-01-11", "sale_id": sold["id"],
            "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["B"] }],
        });
        let back = books.record("/customer-returns", &body).await;
        let corrected = books.correct("2027-01-12", unit_line("B", 100)).await;
        books
            .cancel_refused(&back, "2027-01-12", "layer_consumed")
            .await;
        books.undo(&corrected, "2027-01-12").await;
        books.undo(&back, "2027-01-12").await;
        books.check_every_day().await;
    }
}

#[tokio::test]
async fn opening_with_a_correction_cannot_be_cancelled() {
    for books in all_books(0).await {
        let corrected = books.correct("2027-01-10", flour_line(18_000)).await;
        books
            .cancel_refused(&books.opening, "2027-01-10", "has_dependents")
            .await;
        books.undo(&corrected, "2027-01-10").await;
        books.undo(&books.opening, "2027-01-10").await;
        let body = correction("2027-01-10", &[flour_line(1)]);
        books.refused(PATH, &body, "no_opening").await;
    }
}

#[tokio::test]
async fn used_up_line_is_refused() {
    for books in all_books(0).await {
        books.sell("2027-01-10", "10").await;
        let lines = [unit_line("A", 1), flour_line(18_000)];
        let body = correction("2027-01-10", &lines);
        let answer = books.refused(PATH, &body, "layer_consumed").await;
        assert_eq!(answer["details"]["line"], 1);
    }
}

#[tokio::test]
async fn invalid_lines_are_refused() {
    for books in all_books(0).await {
        for bad in [
            flour_line(-1),
            unit_line("Z", 1),
            unit_line("A", 1),
            json!({ "opening_line_no": 2, "cost_base": 1 }),
            json!({ "opening_line_no": 9, "cost_base": 1 }),
            json!({ "opening_line_no": -1, "cost_base": 1 }),
            json!({ "opening_line_no": 1, "cost_base": 1 }),
            json!({ "opening_line_no": 0, "serial": "A", "cost_base": 1 }),
        ] {
            let lines = [unit_line("A", 1), bad];
            let body = correction("2027-01-10", &lines);
            let answer = books.refused(PATH, &body, "validation_error").await;
            assert_eq!(answer["details"]["line"], 1, "{lines:?}");
        }
        let unchanged = [flour_line(0), unit_line("B", 5_000)];
        for body in [
            correction("2027-01-10", &[]),
            correction("2027-01-10", &unchanged),
            correction("2026-12-31", &[flour_line(1)]),
        ] {
            books.refused(PATH, &body, "validation_error").await;
        }
    }
}

#[tokio::test]
async fn only_owners() {
    for books in all_books(0).await {
        let body = correction("2027-01-10", &[flour_line(18_000)]);
        for token in [
            books.app.bookkeeper_token().await,
            books.app.viewer_token().await,
        ] {
            let answer = post(&books.app, PATH, &token, &body).await;
            assert_error(&books.app, answer, 403, "forbidden");
        }
        let answer = post(&books.app, PATH, "nope", &body).await;
        assert_error(&books.app, answer, 401, "unauthenticated");
        assert_eq!(operations(&books.app, &books.token).await.len(), 1);
        books.record(PATH, &body).await;
    }
}

#[tokio::test]
async fn a_retried_correction_is_recorded_once() {
    for books in all_books(0).await {
        let body = correction("2027-01-10", &[flour_line(18_000)]);
        let mut answers = Vec::new();
        for replayed in [false, true] {
            let response = books
                .app
                .client
                .post(books.app.url(&format!("/api/v1{PATH}")))
                .bearer_auth(&books.token)
                .header("Idempotency-Key", Uuid::from_u128(5).to_string())
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 201, "{}", books.app.engine);
            let header = response.headers().contains_key("Idempotency-Replayed");
            assert_eq!(header, replayed, "{}", books.app.engine);
            answers.push(response.json::<Value>().await.unwrap());
        }
        assert_eq!(answers[0], answers[1], "{}", books.app.engine);
        assert_eq!(books.flour_left().await, ("10".to_owned(), 18_000));
    }
}

struct Seeded(u64);

impl Seeded {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

const REFUSALS: [&str; 6] = [
    "insufficient_stock",
    AT_DATE,
    "serial_unavailable",
    "serial_unavailable_at_date",
    "layer_consumed",
    "validation_error",
];

const EXPECTED: [&str; 9] = [
    "/opening/cost-corrections: up",
    "/opening/cost-corrections: down",
    "/opening/cost-corrections: insufficient_stock_at_date",
    "/sales: ok",
    "/sales: insufficient_stock_at_date",
    "cancel sale: ok",
    "cancel cost_correction: up",
    "cancel cost_correction: down",
    "cancel cost_correction: layer_consumed",
];

impl Books {
    fn random_request(&self, random: &mut Seeded, date: &str) -> (&'static str, Value) {
        let serial = ["A", "B"][random.next(2) as usize];
        let cost = random.next(20_000) as i64;
        let quantity = (1 + random.next(4)).to_string();
        match random.next(8) {
            0 => (PATH, correction(date, &[flour_line(cost)])),
            1 => (PATH, correction(date, &[unit_line(serial, cost)])),
            2..=5 => ("/sales", sale(&self.flour, date, &quantity, None)),
            6 => ("/sales", sale(&self.phone, date, "1", Some(&[serial]))),
            _ => (
                "/inventory-adjustments",
                json!({
                    "date": date,
                    "lines": [{
                        "product_id": self.flour, "kind": "shrinkage", "direction": "out",
                        "quantity": quantity,
                    }],
                }),
            ),
        }
    }

    async fn used_around_a_correction(&self, random: &mut Seeded) -> Vec<Value> {
        let quantity = |random: &mut Seeded| (1 + random.next(4)).to_string();
        let cheap = self.sell("2027-01-05", &quantity(random)).await;
        let cost = 1_000 + random.next(20_000) as i64;
        let corrected = self.correct("2027-01-06", flour_line(cost)).await;
        let dear = self.sell("2027-01-10", &quantity(random)).await;
        vec![cheap, corrected, dear]
    }

    async fn random_step(
        &self,
        random: &mut Seeded,
        open: NaiveDate,
        active: &mut Vec<Value>,
    ) -> String {
        let days = (day("2027-03-31") - open).num_days() as u64 + 1;
        let date = (open + Duration::days(random.next(days) as i64)).to_string();
        let (name, (status, answer)) = if random.next(3) == 0 && !active.is_empty() {
            let closed: Vec<usize> = (0..active.len())
                .filter(|at| day(active[*at]["date"].as_str().unwrap()) < open)
                .collect();
            let at = if closed.is_empty() || random.next(3) == 0 {
                random.next(active.len() as u64) as usize
            } else {
                closed[random.next(closed.len() as u64) as usize]
            };
            let answer = cancel(&self.app, &self.token, &active[at], &date).await;
            let name = format!("cancel {}", active[at]["kind"].as_str().unwrap());
            if answer.0 == 201 {
                active.remove(at);
            }
            (name, answer)
        } else {
            let (path, body) = self.random_request(random, &date);
            let answer = post(&self.app, path, &self.token, &body).await;
            if answer.0 == 201 {
                active.push(answer.1["operation"].clone());
            }
            (path.to_owned(), answer)
        };
        let outcome = if status == 201 {
            match net(&answer["operation"], "opening_balance_equity") {
                0 => "ok",
                1.. => "down",
                _ => "up",
            }
        } else {
            let code = answer["code"].as_str().unwrap();
            assert!(REFUSALS.contains(&code), "{}: {answer}", self.app.engine);
            code
        };
        format!("{name}: {outcome}")
    }
}

#[tokio::test]
async fn inventory_agrees_with_its_account_and_is_never_negative_on_any_date() {
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for seed in [25, 28] {
        for books in all_books(0).await {
            let mut random = Seeded(seed);
            let mut active = books.used_around_a_correction(&mut random).await;
            for (open, closed, steps) in [
                ("2027-01-01", None, 15),
                ("2027-02-01", Some("2027-01-31"), 60),
                ("2027-03-01", Some("2027-02-28"), 45),
            ] {
                if let Some(through) = closed {
                    books.close(through).await;
                }
                for step in 1..=steps {
                    let outcome = books.random_step(&mut random, day(open), &mut active);
                    *seen.entry(outcome.await).or_default() += 1;
                    if step % 15 == 0 {
                        books.check_every_day().await;
                    }
                }
            }
        }
    }
    for expected in EXPECTED {
        assert!(seen.contains_key(expected), "no {expected} in {seen:?}");
    }
}

#[tokio::test]
async fn the_openapi_document_describes_cost_corrections() {
    for books in all_books(0).await {
        let (_, document) = get(&books.app, "/openapi.json", &books.token).await;
        let route = &document["paths"]["/api/v1/opening/cost-corrections"]["post"];
        assert_eq!(route["tags"], json!(["opening"]));
        for status in ["201", "401", "403", "409", "422", "500"] {
            assert!(route["responses"][status].is_object(), "{status}");
        }
    }
}
