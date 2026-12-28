mod common;

use std::collections::HashSet;

use chrono::{Duration, NaiveDate};
use common::{
    TestApp, assert_error, cancel, cancelled, consumptions, created, engines_at, get, operation_id,
    operations, post, product, serial_statuses, stock,
};
use serde_json::{Value, json};
use uuid::Uuid;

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

const SEEDS: [u64; 2] = [17, 24];

fn year_end() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 12, 31).unwrap()
}

fn first_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
}

fn last_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 3, 31).unwrap()
}

fn request(kind: u64, product_id: &str, date: NaiveDate, quantity: u64) -> (&'static str, Value) {
    let date = date.to_string();
    let quantity = quantity.to_string();
    match kind {
        0 => (
            "/purchases",
            json!({
                "date": date, "currency": "MXN", "payment": { "type": "credit" },
                "lines": [{ "product_id": product_id, "quantity": quantity, "unit_price": 100, "tax": "exempt" }],
            }),
        ),
        1 => (
            "/sales",
            json!({
                "date": date, "currency": "MXN", "payment": { "type": "credit" },
                "lines": [{ "product_id": product_id, "quantity": quantity, "unit_price": 300, "tax": "exempt" }],
            }),
        ),
        2 => (
            "/inventory-adjustments",
            json!({
                "date": date,
                "lines": [{ "product_id": product_id, "kind": "shrinkage", "direction": "out", "quantity": quantity }],
            }),
        ),
        _ => (
            "/inventory-adjustments",
            json!({
                "date": date,
                "lines": [{
                    "product_id": product_id, "kind": "count", "direction": "in", "quantity": quantity,
                    "value_base": 150,
                }],
            }),
        ),
    }
}

async fn close(app: &TestApp, token: &str, through: &str) {
    let (status, body) = post(app, "/periods/close", token, &json!({ "through": through })).await;
    assert!((200..300).contains(&status), "{}: {body}", app.engine);
}

struct Move {
    operation: usize,
    layer: Uuid,
    from: NaiveDate,
    until: Option<NaiveDate>,
    milli: i64,
    cost: i64,
}

#[derive(Default)]
struct Books {
    operations: Vec<(u64, Value, Option<usize>)>,
    cancelled: HashSet<usize>,
    moves: Vec<Move>,
}

fn date_of(operation: &Value) -> NaiveDate {
    operation["date"].as_str().unwrap().parse().unwrap()
}

fn days_from(from: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    from.iter_days().take_while(|day| *day <= last_day())
}

impl Books {
    fn on(&self, layer: Uuid, day: NaiveDate) -> impl Iterator<Item = &Move> {
        self.moves.iter().filter(move |row| {
            row.layer == layer && row.from <= day && row.until.is_none_or(|until| until > day)
        })
    }

    fn holds(&self, layer: Uuid, day: NaiveDate) -> i64 {
        self.on(layer, day).map(|row| row.milli).sum()
    }

    fn arrivals(&self) -> impl Iterator<Item = &Move> {
        self.moves
            .iter()
            .filter(|row| row.milli > 0 && row.until.is_none())
    }

    fn can_leave(&self, date: NaiveDate) -> i64 {
        self.arrivals()
            .filter(|arrival| arrival.from <= date)
            .map(|arrival| {
                let lowest = days_from(date).map(|day| self.holds(arrival.layer, day));
                lowest.min().unwrap()
            })
            .sum()
    }

    fn cautious(&self, date: NaiveDate) -> i64 {
        self.arrivals()
            .filter(|arrival| arrival.from <= date)
            .map(|arrival| {
                let away: i64 = self
                    .moves
                    .iter()
                    .filter(|row| row.layer == arrival.layer && row.milli < 0)
                    .filter(|row| row.until.is_some_and(|until| until > date.max(row.from)))
                    .map(|row| row.milli)
                    .sum();
                (self.holds(arrival.layer, last_day()) + away).max(0)
            })
            .sum()
    }

    fn remaining(&self) -> i64 {
        self.arrivals()
            .map(|arrival| self.holds(arrival.layer, last_day()))
            .sum()
    }

    fn removal(&self, operation: usize, date: NaiveDate) -> Option<&'static str> {
        let arrival = self
            .moves
            .iter()
            .find(|row| row.operation == operation && row.milli > 0)?;
        if self.holds(arrival.layer, last_day()) < arrival.milli {
            Some("layer_consumed")
        } else if days_from(date).any(|day| self.holds(arrival.layer, day) < arrival.milli) {
            Some("insufficient_stock_at_date")
        } else {
            None
        }
    }

    async fn add(&mut self, app: &TestApp, kind: u64, operation: Value, parent: Option<usize>) {
        let index = self.operations.len();
        let from = date_of(&operation);
        let id = operation_id(&operation);
        let mut tx = app.store().begin().await.unwrap();
        for layer in tx.layers_for_operation(id).await.unwrap() {
            self.moves.push(Move {
                operation: index,
                layer: layer.id,
                from,
                until: None,
                milli: layer.qty_in.milli(),
                cost: 0,
            });
        }
        for row in tx.consumptions_for_operation(id).await.unwrap() {
            self.moves.push(Move {
                operation: index,
                layer: row.layer_id,
                from,
                until: None,
                milli: -row.quantity.milli(),
                cost: row.cost,
            });
        }
        self.operations.push((kind, operation, parent));
    }

    async fn check(&self, app: &TestApp) {
        let mut tx = app.store().begin().await.unwrap();
        for arrival in self.moves.iter().filter(|row| row.milli > 0) {
            for day in days_from(first_day()) {
                let held = self.holds(arrival.layer, day);
                assert!(held >= 0, "{}: a layer holds {held} on {day}", app.engine);
            }
            if arrival.until.is_some() {
                continue;
            }
            let layer = &tx.layers_by_id(&[arrival.layer]).await.unwrap()[0];
            assert_eq!(
                layer.qty_remaining.milli(),
                self.holds(layer.id, last_day()),
                "{}",
                app.engine
            );
            let taken: i64 = self.on(layer.id, last_day()).map(|row| row.cost).sum();
            assert_eq!(
                taken + layer.cost_remaining,
                layer.cost_in,
                "{}",
                app.engine
            );
            assert!(layer.cost_remaining >= 0, "{}", app.engine);
            assert!(
                layer.qty_remaining.is_positive() || layer.cost_remaining == 0,
                "{}: an empty layer keeps {}",
                app.engine,
                layer.cost_remaining
            );
        }
        assert!(self.moves.iter().all(|row| row.cost >= 0), "{}", app.engine);
    }
}

#[derive(Default)]
struct Outcomes {
    accepted: u32,
    refused: u32,
    brought_back: u32,
    spared: u32,
    discounted: u32,
}

async fn random_step(
    app: &TestApp,
    (token, product_id): (&str, &str),
    random: &mut Seeded,
    open: NaiveDate,
    books: &mut Books,
    outcomes: &mut Outcomes,
) {
    let days = (last_day() - open).num_days() as u64 + 1;
    let date = open + Duration::days(random.next(days) as i64);
    let step = random.next(10);
    if step >= 7 {
        let candidates: Vec<usize> = (0..books.operations.len())
            .filter(|index| !books.cancelled.contains(index))
            .filter(|index| step == 7 || date_of(&books.operations[*index].1) < open)
            .collect();
        if candidates.is_empty() {
            return;
        }
        let index = candidates[random.next(candidates.len() as u64) as usize];
        let (kind, operation, _) = &books.operations[index];
        let own = date_of(operation);
        let posted = if own < open { date } else { own };
        let has_discount = books
            .operations
            .iter()
            .enumerate()
            .any(|(at, row)| row.2 == Some(index) && !books.cancelled.contains(&at));
        let expected = if has_discount {
            Some("has_dependents")
        } else {
            books.removal(index, posted)
        };
        let (status, body) = cancel(app, token, operation, &date.to_string()).await;
        if *kind == 4 && status == 409 {
            assert_eq!(body["code"], "layer_consumed", "{}: {body}", app.engine);
            return;
        }
        assert_eq!(body["code"].as_str(), expected, "{}: {body}", app.engine);
        if expected.is_some() {
            return;
        }
        assert_eq!(status, 201, "{}: {body}", app.engine);
        outcomes.brought_back += u32::from(posted > own && matches!(kind, 1 | 2));
        books.cancelled.insert(index);
        for row in &mut books.moves {
            if row.operation == index {
                row.until = Some(posted);
            }
        }
    } else if step == 6 {
        let bought: Vec<usize> = (0..books.operations.len())
            .filter(|index| books.operations[*index].0 == 0 && !books.cancelled.contains(index))
            .collect();
        if bought.is_empty() {
            return;
        }
        let parent = bought[random.next(bought.len() as u64) as usize];
        let purchase = &books.operations[parent].1;
        let body = json!({
            "date": date.max(date_of(purchase)).to_string(), "operation_id": purchase["id"],
            "lines": [{ "source_line_no": 0, "subtotal": 1 + random.next(90) }],
        });
        let (status, mut answer) = post(app, "/purchase-discounts", token, &body).await;
        if status == 422 {
            return;
        }
        assert_eq!(status, 201, "{}: {answer}", app.engine);
        outcomes.discounted += 1;
        let operation = answer["operation"].take();
        books.add(app, 4, operation, Some(parent)).await;
    } else {
        let kinds = if open == first_day() {
            [0, 3, 0, 1, 1, 2]
        } else {
            [0, 1, 1, 1, 2, 2]
        };
        let kind = kinds[step as usize];
        let most = if matches!(kind, 0 | 3) { 12 } else { 5 };
        let quantity = 1 + random.next(most);
        let wanted = quantity as i64 * 1_000;
        let expected = if matches!(kind, 0 | 3) || books.can_leave(date) >= wanted {
            None
        } else if books.remaining() >= wanted {
            Some("insufficient_stock_at_date")
        } else {
            Some("insufficient_stock")
        };
        let (path, body) = request(kind, product_id, date, quantity);
        let (status, mut answer) = post(app, path, token, &body).await;
        assert_eq!(
            answer["code"].as_str(),
            expected,
            "{}: {quantity} on {date}: {answer}",
            app.engine
        );
        if expected.is_some() {
            outcomes.refused += 1;
            return;
        }
        assert_eq!(status, 201, "{}: {answer}", app.engine);
        if matches!(kind, 1 | 2) {
            outcomes.accepted += 1;
            outcomes.spared += u32::from(books.cautious(date) < wanted);
        }
        books.add(app, kind, answer["operation"].take(), None).await;
    }
}

#[tokio::test]
async fn running_stock_never_negative() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let mut sequences = Vec::new();
        for seed in SEEDS {
            let product_id = product(&app, &token, &format!("Cable {seed}"), false).await;
            sequences.push((Seeded(seed), product_id, Books::default()));
        }
        let mut outcomes = Outcomes::default();
        for (open, closed) in [
            ("2027-01-01", None),
            ("2027-02-01", Some("2027-01-31")),
            ("2027-03-01", Some("2027-02-28")),
        ] {
            if let Some(through) = closed {
                close(&app, &token, through).await;
            }
            let open: NaiveDate = open.parse().unwrap();
            for (random, product_id, books) in &mut sequences {
                for _ in 0..40 {
                    let who = (token.as_str(), product_id.as_str());
                    random_step(&app, who, random, open, books, &mut outcomes).await;
                }
                books.check(&app).await;
            }
        }
        assert!(outcomes.accepted > 0, "{}", app.engine);
        assert!(outcomes.refused > 0, "{}", app.engine);
        assert!(outcomes.brought_back > 0, "{}", app.engine);
        assert!(outcomes.spared > 0, "{}", app.engine);
        assert!(outcomes.discounted > 0, "{}", app.engine);
    }
}

#[tokio::test]
async fn a_forgotten_exit_may_take_what_later_ones_left() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let mut products = Vec::new();
        for path in ["sale", "supplier return"] {
            let id = product(&app, &token, path, false).await;
            let bought = buy(&app, &token, &id, "2027-10-04", 10).await;
            let used = sell(&app, &token, &id, "2027-10-05", 4).await;
            products.push((path, id, bought, used));
        }
        close(&app, &token, "2027-10-31").await;
        for (path, id, bought, used) in &products {
            cancelled(&app, &token, used, "2027-12-20").await;
            sell(&app, &token, id, "2027-12-25", 6).await;
            let in_all = ("insufficient_stock", "4");
            sale_refused(&app, &token, id, ("2027-11-10", 5), in_all).await;
            let (route, body) = exit(path, id, bought, "", "2027-11-10", "4");
            let gap = created(&app, route, &token, "operation", &body).await;
            assert_eq!(consumptions(&app, &gap).await, [(0, "4".to_owned(), 400)]);
            assert_eq!(stock(&app, &token, id).await, ("0".to_owned(), 0));
        }
    }
}

#[tokio::test]
async fn emptying_a_layer_takes_its_whole_cost_and_may_leave_a_cent_in_the_gap() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let body = json!({
            "date": "2027-10-04",
            "lines": [{
                "product_id": cable, "kind": "count", "direction": "in", "quantity": "3",
                "value_base": 100,
            }],
        });
        created(&app, "/inventory-adjustments", &token, "operation", &body).await;
        let first = sell(&app, &token, &cable, "2027-10-05", 1).await;
        let second = sell(&app, &token, &cable, "2027-10-06", 1).await;
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &first, "2027-11-15").await;
        cancelled(&app, &token, &second, "2027-12-20").await;
        let later = sell(&app, &token, &cable, "2027-12-25", 1).await;
        let gap = sell(&app, &token, &cable, "2027-11-16", 2).await;
        let mut costs = Vec::new();
        for sale in [&first, &second, &later, &gap] {
            costs.push(consumptions(&app, sale).await[0].2);
        }
        assert_eq!(costs, [33, 34, 33, 67], "{}", app.engine);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
        for (month, value) in [(11, -1), (12, 0)] {
            let path = format!("/reports/inventory?period=month&year=2027&month={month}");
            let (status, report) = get(&app, &path, &token).await;
            assert_eq!(status, 200, "{}: {report}", app.engine);
            assert_eq!(report["total_value"], value, "{}: {month}", app.engine);
        }
    }
}

const PATHS: [&str; 5] = [
    "sale",
    "shrinkage",
    "count",
    "production",
    "supplier return",
];

async fn finished_good(app: &TestApp, token: &str) -> String {
    let body = json!({
        "name": "Box", "kind": "finished_good", "unit": "pza", "serial_tracked": false,
    });
    let made = created(app, "/products", token, "product", &body).await;
    made["id"].as_str().unwrap().to_owned()
}

async fn raw_material(app: &TestApp, token: &str, name: &str) -> String {
    let body = json!({
        "name": name, "kind": "raw_material", "unit": "pza", "serial_tracked": false,
    });
    let made = created(app, "/products", token, "product", &body).await;
    made["id"].as_str().unwrap().to_owned()
}

fn exit(
    path: &str,
    product_id: &str,
    purchase: &Value,
    made: &str,
    date: &str,
    quantity: &str,
) -> (&'static str, Value) {
    match path {
        "sale" => (
            "/sales",
            json!({
                "date": date, "currency": "MXN", "payment": { "type": "credit" },
                "lines": [{ "product_id": product_id, "quantity": quantity, "unit_price": 300, "tax": "exempt" }],
            }),
        ),
        "production" => (
            "/production-orders",
            json!({
                "date": date, "product_id": made, "quantity": "1",
                "inputs": [{ "product_id": product_id, "quantity": quantity, "unit": "pza" }],
            }),
        ),
        "supplier return" => (
            "/supplier-returns",
            json!({
                "date": date, "purchase_id": purchase["id"],
                "lines": [{ "source_line_no": 0, "quantity": quantity }],
            }),
        ),
        kind => (
            "/inventory-adjustments",
            json!({
                "date": date,
                "lines": [{ "product_id": product_id, "kind": kind, "direction": "out", "quantity": quantity }],
            }),
        ),
    }
}

async fn buy(app: &TestApp, token: &str, product_id: &str, date: &str, quantity: u64) -> Value {
    let (path, body) = request(0, product_id, date.parse().unwrap(), quantity);
    created(app, path, token, "operation", &body).await
}

async fn sell(app: &TestApp, token: &str, product_id: &str, date: &str, quantity: u64) -> Value {
    let (path, body) = request(1, product_id, date.parse().unwrap(), quantity);
    created(app, path, token, "operation", &body).await
}

async fn sale_refused(
    app: &TestApp,
    token: &str,
    product_id: &str,
    (date, quantity): (&str, u64),
    (code, available): (&str, &str),
) {
    let before = (
        stock(app, token, product_id).await,
        operations(app, token).await,
    );
    let (path, body) = request(1, product_id, date.parse().unwrap(), quantity);
    let (status, answer) = post(app, path, token, &body).await;
    let message = answer["message"].to_string();
    assert_error(app, (status, answer), 409, code);
    assert!(
        message.ends_with(&format!(": {available} available\"")),
        "{}: {message}",
        app.engine
    );
    let after = (
        stock(app, token, product_id).await,
        operations(app, token).await,
    );
    assert_eq!(after, before, "{}", app.engine);
}

async fn count_in(app: &TestApp, token: &str, product_id: &str, value: i64) {
    let body = json!({
        "date": "2027-10-04",
        "lines": [{
            "product_id": product_id, "kind": "count", "direction": "in", "quantity": "10",
            "value_base": value,
        }],
    });
    created(app, "/inventory-adjustments", token, "operation", &body).await;
}

#[tokio::test]
async fn every_exit_waits_for_the_cancellation_that_brings_goods_back() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let made = finished_good(&app, &token).await;
        let mut used = Vec::new();
        for path in PATHS {
            let id = raw_material(&app, &token, path).await;
            let bought = buy(&app, &token, &id, "2027-10-04", 5).await;
            let (route, body) = exit(path, &id, &bought, &made, "2027-10-05", "5");
            let out = created(&app, route, &token, "operation", &body).await;
            used.push((path, id, bought, out));
        }
        close(&app, &token, "2027-10-31").await;
        for (path, id, bought, out) in &used {
            cancelled(&app, &token, out, "2027-12-20").await;
            let before = (
                stock(&app, &token, id).await,
                operations(&app, &token).await,
            );
            assert_eq!(before.0, ("5".to_owned(), 500), "{}: {path}", app.engine);
            for date in ["2027-11-10", "2027-12-19"] {
                let (route, body) = exit(path, id, bought, &made, date, "5");
                let (status, answer) = post(&app, route, &token, &body).await;
                assert_eq!(status, 409, "{}: {path} {answer}", app.engine);
                assert_eq!(answer["details"]["line"], 0, "{}: {path}", app.engine);
                assert_eq!(
                    answer["message"],
                    format!("insufficient stock for {path} on {date}: 0 available"),
                    "{}",
                    app.engine
                );
                assert_error(&app, (status, answer), 409, "insufficient_stock_at_date");
            }
            let after = (
                stock(&app, &token, id).await,
                operations(&app, &token).await,
            );
            assert_eq!(after, before, "{}: {path}", app.engine);
            let (route, body) = exit(path, id, bought, &made, "2027-12-20", "5");
            created(&app, route, &token, "operation", &body).await;
            assert_eq!(stock(&app, &token, id).await, ("0".to_owned(), 0));
        }
    }
}

#[tokio::test]
async fn a_cancellation_on_the_same_day_holds_nothing() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let phone = product(&app, &token, "Phone", true).await;
        buy(&app, &token, &cable, "2027-10-04", 5).await;
        buy_units(&app, &token, &phone, &["A"]).await;
        let sold = sell(&app, &token, &cable, "2027-10-20", 5).await;
        let unit = created(
            &app,
            "/sales",
            &token,
            "operation",
            &unit_sale(&phone, "A", "2027-10-20"),
        )
        .await;
        for sale in [&sold, &unit] {
            let undone = cancelled(&app, &token, sale, "2027-12-20").await;
            assert_eq!(undone["date"], "2027-10-20");
        }
        sell(&app, &token, &cable, "2027-10-10", 5).await;
        let body = unit_sale(&phone, "A", "2027-10-10");
        created(&app, "/sales", &token, "operation", &body).await;
    }
}

#[tokio::test]
async fn part_of_a_layer_leaves_at_its_exact_cost() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        count_in(&app, &token, &cable, 1_001).await;
        let used = sell(&app, &token, &cable, "2027-10-05", 4).await;
        assert_eq!(consumptions(&app, &used).await, [(0, "4".to_owned(), 400)]);
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &used, "2027-12-20").await;

        let at_date = ("insufficient_stock_at_date", "6");
        sale_refused(&app, &token, &cable, ("2027-11-10", 7), at_date).await;
        sale_refused(&app, &token, &cable, ("2027-11-10", 10), at_date).await;
        let in_all = ("insufficient_stock", "10");
        sale_refused(&app, &token, &cable, ("2027-11-10", 11), in_all).await;

        let mut gap = sell(&app, &token, &cable, "2027-11-10", 6).await;
        assert_eq!(consumptions(&app, &gap).await, [(0, "6".to_owned(), 601)]);
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 400));
        cancelled(&app, &token, &gap, "2027-11-10").await;
        assert_eq!(stock(&app, &token, &cable).await, ("10".to_owned(), 1_001));

        gap = sell(&app, &token, &cable, "2027-11-10", 5).await;
        let first = consumptions(&app, &gap).await[0].2;
        sale_refused(
            &app,
            &token,
            &cable,
            ("2027-11-10", 2),
            ("insufficient_stock_at_date", "1"),
        )
        .await;
        let next = sell(&app, &token, &cable, "2027-11-11", 1).await;
        assert_eq!(first + consumptions(&app, &next).await[0].2, 601);
        let last = sell(&app, &token, &cable, "2027-12-20", 4).await;
        assert_eq!(consumptions(&app, &last).await, [(0, "4".to_owned(), 400)]);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn late_cancellations_add_up_only_while_both_hold() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "2027-10-04", 10).await;
        let first = sell(&app, &token, &cable, "2027-10-05", 3).await;
        let second = sell(&app, &token, &cable, "2027-10-06", 4).await;
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &first, "2027-11-15").await;
        cancelled(&app, &token, &second, "2027-12-20").await;
        let code = "insufficient_stock_at_date";
        sale_refused(&app, &token, &cable, ("2027-11-14", 4), (code, "3")).await;
        sale_refused(&app, &token, &cable, ("2027-11-15", 7), (code, "6")).await;
        sell(&app, &token, &cable, "2027-11-15", 6).await;
        sell(&app, &token, &cable, "2027-12-20", 4).await;
    }
}

#[tokio::test]
async fn an_exit_in_the_gap_takes_from_the_next_layer() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let old = buy(&app, &token, &cable, "2027-10-04", 5).await;
        let used = sell(&app, &token, &cable, "2027-10-05", 4).await;
        let new = buy(&app, &token, &cable, "2027-10-06", 5).await;
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &used, "2027-12-20").await;
        let gap = sell(&app, &token, &cable, "2027-11-10", 3).await;
        let mut tx = app.store().begin().await.unwrap();
        let mut left = Vec::new();
        for purchase in [&old, &new] {
            let layers = tx
                .layers_for_operation(operation_id(purchase))
                .await
                .unwrap();
            left.push(layers[0].qty_remaining.to_string());
        }
        assert_eq!(left, ["4", "3"], "{}", app.engine);
        assert_eq!(
            tx.consumptions_for_operation(operation_id(&gap))
                .await
                .unwrap()
                .len(),
            2
        );
    }
}

async fn buy_units(app: &TestApp, token: &str, product_id: &str, serials: &[&str]) -> Value {
    let body = json!({
        "date": "2027-10-04", "currency": "MXN", "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id, "quantity": serials.len().to_string(), "unit_price": 500,
            "tax": "exempt", "serials": serials,
        }],
    });
    created(app, "/purchases", token, "operation", &body).await
}

fn unit_sale(product_id: &str, serial: &str, date: &str) -> Value {
    json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id, "quantity": "1", "unit_price": 900, "tax": "exempt",
            "serials": [serial],
        }],
    })
}

fn unit_exit(
    path: &str,
    product_id: &str,
    purchase: &Value,
    serial: &str,
    date: &str,
) -> (&'static str, Value) {
    match path {
        "sale" => ("/sales", unit_sale(product_id, serial, date)),
        "supplier return" => (
            "/supplier-returns",
            json!({
                "date": date, "purchase_id": purchase["id"],
                "lines": [{ "source_line_no": 0, "quantity": "1", "serials": [serial] }],
            }),
        ),
        _ => (
            "/inventory-adjustments",
            json!({
                "date": date,
                "lines": [{
                    "product_id": product_id, "kind": "shrinkage", "direction": "out",
                    "quantity": "1", "serials": [serial],
                }],
            }),
        ),
    }
}

#[tokio::test]
async fn a_unit_brought_back_late_cannot_leave_before_it() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let paths = ["sale", "shrinkage", "supplier return"];
        let bought = buy_units(&app, &token, &phone, &paths).await;
        let mut used = Vec::new();
        for path in paths {
            let (route, body) = unit_exit(path, &phone, &bought, path, "2027-10-05");
            used.push(created(&app, route, &token, "operation", &body).await);
        }
        close(&app, &token, "2027-10-31").await;
        for (path, out) in paths.into_iter().zip(&used) {
            cancelled(&app, &token, out, "2027-12-20").await;
            let before = (
                serial_statuses(&app, &token, &phone).await,
                operations(&app, &token).await,
            );
            for date in ["2027-11-10", "2027-12-19"] {
                let (route, body) = unit_exit(path, &phone, &bought, path, date);
                let answer = post(&app, route, &token, &body).await;
                assert_error(&app, answer, 409, "serial_unavailable_at_date");
            }
            let after = (
                serial_statuses(&app, &token, &phone).await,
                operations(&app, &token).await,
            );
            assert_eq!(after, before, "{}: {path}", app.engine);
            let (route, body) = unit_exit(path, &phone, &bought, path, "2027-12-20");
            created(&app, route, &token, "operation", &body).await;
        }
    }
}

#[tokio::test]
async fn a_purchase_cannot_be_cancelled_before_its_goods_are_back() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let phone = product(&app, &token, "Phone", true).await;
        let goods = buy(&app, &token, &cable, "2027-10-04", 5).await;
        let units = buy_units(&app, &token, &phone, &["A"]).await;
        let sold = sell(&app, &token, &cable, "2027-10-05", 2).await;
        let body = unit_sale(&phone, "A", "2027-10-05");
        let unit = created(&app, "/sales", &token, "operation", &body).await;
        close(&app, &token, "2027-10-31").await;
        for sale in [&sold, &unit] {
            cancelled(&app, &token, sale, "2027-12-20").await;
        }
        let before = operations(&app, &token).await;
        for (purchase, code) in [
            (&goods, "insufficient_stock_at_date"),
            (&units, "serial_unavailable_at_date"),
        ] {
            for date in ["2027-11-10", "2027-12-19"] {
                let answer = cancel(&app, &token, purchase, date).await;
                assert_error(&app, answer, 409, code);
            }
        }
        assert_eq!(operations(&app, &token).await, before, "{}", app.engine);
        for purchase in [&goods, &units] {
            cancelled(&app, &token, purchase, "2027-12-20").await;
        }
        let (status, report) = get(
            &app,
            "/reports/inventory?period=month&year=2027&month=11",
            &token,
        )
        .await;
        assert_eq!(status, 200, "{}: {report}", app.engine);
        assert_eq!(report["total_value"], 300, "{}", app.engine);
    }
}

#[tokio::test]
async fn a_purchase_of_a_returned_unit_cannot_be_cancelled_before_the_return() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let phone = product(&app, &token, "Phone", true).await;
        let bought = buy_units(&app, &token, &phone, &["A"]).await;
        let body = unit_sale(&phone, "A", "2027-10-05");
        let sold = created(&app, "/sales", &token, "operation", &body).await;
        let body = json!({
            "date": "2027-10-20", "sale_id": sold["id"],
            "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["A"] }],
        });
        let back = created(&app, "/customer-returns", &token, "operation", &body).await;
        let answer = cancel(&app, &token, &bought, "2027-12-20").await;
        assert_error(&app, answer, 409, "serial_unavailable_at_date");
        for operation in [&back, &sold, &bought] {
            cancelled(&app, &token, operation, "2027-12-20").await;
        }
    }
}

#[tokio::test]
async fn a_layer_made_cheaper_after_its_goods_came_back_gives_nothing_before_that() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        let bought = buy(&app, &token, &cable, "2027-10-04", 10).await;
        let used = sell(&app, &token, &cable, "2027-10-05", 4).await;
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &used, "2027-12-20").await;
        let discount = json!({
            "date": "2027-12-21", "operation_id": bought["id"],
            "lines": [{ "source_line_no": 0, "subtotal": 700 }],
        });
        created(&app, "/purchase-discounts", &token, "operation", &discount).await;
        let (path, early) = request(1, &cable, "2027-11-10".parse().unwrap(), 6);
        let answer = post(&app, path, &token, &early).await;
        assert_error(&app, answer, 409, "insufficient_stock_at_date");
        assert_eq!(stock(&app, &token, &cable).await, ("10".to_owned(), 300));
        let sold = sell(&app, &token, &cable, "2027-12-21", 10).await;
        assert_eq!(consumptions(&app, &sold).await, [(0, "10".to_owned(), 300)]);
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn two_lines_of_one_product_share_what_is_free() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let cable = product(&app, &token, "Cable", false).await;
        buy(&app, &token, &cable, "2027-10-04", 10).await;
        let used = sell(&app, &token, &cable, "2027-10-05", 4).await;
        close(&app, &token, "2027-10-31").await;
        cancelled(&app, &token, &used, "2027-12-20").await;
        let sale = |second: &str| {
            let line = |quantity: &str| json!({ "product_id": cable, "quantity": quantity, "unit_price": 300, "tax": "exempt" });
            json!({
                "date": "2027-11-10", "currency": "MXN", "payment": { "type": "credit" },
                "lines": [line("4"), line(second)],
            })
        };
        let (status, answer) = post(&app, "/sales", &token, &sale("3")).await;
        assert_eq!(answer["details"]["line"], 1, "{}: {answer}", app.engine);
        assert_eq!(
            answer["message"], "insufficient stock for Cable on 2027-11-10: 2 available",
            "{}",
            app.engine
        );
        assert_error(&app, (status, answer), 409, "insufficient_stock_at_date");
        let sold = created(&app, "/sales", &token, "operation", &sale("2")).await;
        assert_eq!(
            consumptions(&app, &sold).await,
            [(0, "4".to_owned(), 400), (1, "2".to_owned(), 200)],
            "{}",
            app.engine
        );
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 400));
    }
}
