mod common;

use std::collections::HashMap;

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

const SEEDS: [u64; 2] = [42, 20_270_101];
const DAYS: u64 = 60;
const CLOSED_DAYS: u64 = 31;

fn year_end() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 12, 31).unwrap()
}

fn first_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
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

struct Recorded {
    operation: Value,
    kind: u64,
    until: Option<NaiveDate>,
}

async fn close(app: &TestApp, token: &str, through: &str) {
    let (status, body) = post(app, "/periods/close", token, &json!({ "through": through })).await;
    assert!((200..300).contains(&status), "{}: {body}", app.engine);
}

async fn record(
    app: &TestApp,
    token: &str,
    product_id: &str,
    random: &mut Seeded,
    (from, days): (NaiveDate, u64),
    recorded: &mut Vec<Recorded>,
) -> bool {
    let kind = random.next(4);
    let date = from + Duration::days(random.next(days) as i64);
    let quantity = 1 + random.next(5);
    let (path, body) = request(kind, product_id, date, quantity);
    let (status, mut response) = post(app, path, token, &body).await;
    if status == 409 {
        assert!(
            response["code"] == "insufficient_stock"
                || response["code"] == "insufficient_stock_at_date",
            "{}: {response}",
            app.engine
        );
        return false;
    }
    assert_eq!(status, 201, "{}: {path} {response}", app.engine);
    recorded.push(Recorded {
        operation: response["operation"].take(),
        kind,
        until: None,
    });
    true
}

async fn record_sequence(
    app: &TestApp,
    token: &str,
    product_id: &str,
    random: &mut Seeded,
) -> Vec<Recorded> {
    let mut recorded = Vec::new();
    let mut refused = 0;
    for _ in 0..30 {
        let span = (first_day(), DAYS);
        if !record(app, token, product_id, random, span, &mut recorded).await {
            refused += 1;
        }
    }
    assert!(refused > 0, "{}: refused nothing", app.engine);
    recorded
}

async fn cancel_and_record(
    app: &TestApp,
    token: &str,
    product_id: &str,
    random: &mut Seeded,
    recorded: &mut Vec<Recorded>,
) {
    let mut brought_back = 0;
    for _ in 0..60 {
        let open = first_day() + Duration::days(CLOSED_DAYS as i64);
        if random.next(2) == 0 {
            let index = random.next(recorded.len() as u64) as usize;
            let row = &mut recorded[index];
            if row.until.is_some() {
                continue;
            }
            let date = open + Duration::days(random.next(DAYS - CLOSED_DAYS) as i64);
            let (status, body) = cancel(app, token, &row.operation, &date.to_string()).await;
            if status == 409 {
                assert!(
                    body["code"] == "layer_consumed"
                        || body["code"] == "insufficient_stock_at_date",
                    "{}: {body}",
                    app.engine
                );
                continue;
            }
            assert_eq!(status, 201, "{}: {body}", app.engine);
            let until = body["operation"]["date"].as_str().unwrap().parse().unwrap();
            row.until = Some(until);
            let own_date: NaiveDate = row.operation["date"].as_str().unwrap().parse().unwrap();
            if until > own_date && matches!(row.kind, 1 | 2) {
                brought_back += 1;
            }
        } else {
            let span = (open, DAYS - CLOSED_DAYS);
            record(app, token, product_id, random, span, recorded).await;
        }
    }
    assert!(brought_back > 0, "{}: brought nothing back", app.engine);
}

#[tokio::test]
async fn running_stock_never_negative() {
    for app in engines_at(year_end()).await {
        let token = app.owner_token().await;
        let mut sequences = Vec::new();
        for seed in SEEDS {
            let mut random = Seeded(seed);
            let product_id = product(&app, &token, &format!("Cable {seed}"), false).await;
            let recorded = record_sequence(&app, &token, &product_id, &mut random).await;
            sequences.push((seed, random, product_id, recorded));
        }
        close(&app, &token, "2027-01-31").await;
        for (seed, mut random, product_id, mut recorded) in sequences {
            cancel_and_record(&app, &token, &product_id, &mut random, &mut recorded).await;
            let product_uuid = Uuid::parse_str(&product_id).unwrap();

            let mut tx = app.store().begin().await.unwrap();
            let mut layer_dates: HashMap<Uuid, NaiveDate> = HashMap::new();
            let mut moves: Vec<(NaiveDate, Option<NaiveDate>, Uuid, i64)> = Vec::new();
            let mut departures = 0;
            for row in &recorded {
                let id = operation_id(&row.operation);
                for layer in tx.layers_for_operation(id).await.unwrap() {
                    if layer.product_id == product_uuid {
                        moves.push((layer.date, row.until, layer.id, layer.qty_in.milli()));
                        layer_dates.insert(layer.id, layer.date);
                    }
                }
            }
            for row in &recorded {
                let id = operation_id(&row.operation);
                let date: NaiveDate = row.operation["date"].as_str().unwrap().parse().unwrap();
                for taken in tx.consumptions_for_operation(id).await.unwrap() {
                    departures += 1;
                    assert!(
                        layer_dates[&taken.layer_id] <= date,
                        "{}: seed {seed}: a consumption on {date} took a later layer",
                        app.engine
                    );
                    moves.push((date, row.until, taken.layer_id, -taken.quantity.milli()));
                }
            }
            assert!(departures > 0, "{}: seed {seed}", app.engine);
            for offset in 0..DAYS as i64 {
                let day = first_day() + Duration::days(offset);
                for layer_id in layer_dates.keys() {
                    let held: i64 = moves
                        .iter()
                        .filter(|(from, until, id, _)| {
                            id == layer_id && *from <= day && until.is_none_or(|until| until > day)
                        })
                        .map(|(_, _, _, milli)| milli)
                        .sum();
                    assert!(
                        held >= 0,
                        "{}: seed {seed}: a layer holds {held} on {day}",
                        app.engine
                    );
                }
            }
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
async fn a_layer_made_cheaper_after_its_goods_came_back_never_gives_a_negative_cost() {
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
        let gap = sell(&app, &token, &cable, "2027-11-10", 6).await;
        assert_eq!(consumptions(&app, &gap).await, [(0, "6".to_owned(), 0)]);
        assert_eq!(stock(&app, &token, &cable).await, ("4".to_owned(), 300));
        sell(&app, &token, &cable, "2027-12-21", 4).await;
        assert_eq!(stock(&app, &token, &cable).await, ("0".to_owned(), 0));
    }
}
