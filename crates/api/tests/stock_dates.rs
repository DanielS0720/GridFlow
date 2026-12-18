mod common;

use std::collections::HashMap;

use chrono::{Duration, NaiveDate};
use common::{TestApp, engines, operation_id, post, product};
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

async fn record_sequence(app: &TestApp, token: &str, product_id: &str, seed: u64) -> Vec<Value> {
    let mut random = Seeded(seed);
    let mut recorded = Vec::new();
    let mut refused = 0;
    for _ in 0..30 {
        let kind = random.next(4);
        let date = first_day() + Duration::days(random.next(DAYS) as i64);
        let quantity = 1 + random.next(5);
        let (path, body) = request(kind, product_id, date, quantity);
        let (status, mut response) = post(app, path, token, &body).await;
        match status {
            201 => recorded.push(response["operation"].take()),
            409 => {
                assert!(
                    response["code"] == "insufficient_stock"
                        || response["code"] == "insufficient_stock_at_date",
                    "{}: {response}",
                    app.engine
                );
                refused += 1;
            }
            _ => panic!("{}: {path} {status} {response}", app.engine),
        }
    }
    assert!(refused > 0, "{}: seed {seed} refused nothing", app.engine);
    recorded
}

#[tokio::test]
async fn running_stock_never_negative() {
    for app in engines().await {
        let token = app.owner_token().await;
        for seed in SEEDS {
            let product_id = product(&app, &token, &format!("Cable {seed}"), false).await;
            let recorded = record_sequence(&app, &token, &product_id, seed).await;
            let product_uuid = Uuid::parse_str(&product_id).unwrap();

            let mut tx = app.store().begin().await.unwrap();
            let mut arrivals: Vec<(NaiveDate, i64)> = Vec::new();
            let mut layer_dates: HashMap<Uuid, NaiveDate> = HashMap::new();
            let mut departures: Vec<(NaiveDate, Uuid, i64)> = Vec::new();
            for operation in &recorded {
                let id = operation_id(operation);
                let date: NaiveDate = operation["date"].as_str().unwrap().parse().unwrap();
                for layer in tx.layers_for_operation(id).await.unwrap() {
                    if layer.product_id == product_uuid {
                        arrivals.push((layer.date, layer.qty_in.milli()));
                        layer_dates.insert(layer.id, layer.date);
                    }
                }
                for row in tx.consumptions_for_operation(id).await.unwrap() {
                    departures.push((date, row.layer_id, row.quantity.milli()));
                }
            }
            assert!(!departures.is_empty(), "{}: seed {seed}", app.engine);
            for (date, layer_id, _) in &departures {
                assert!(
                    layer_dates[layer_id] <= *date,
                    "{}: seed {seed}: a consumption on {date} took a later layer",
                    app.engine
                );
            }
            for offset in 0..DAYS as i64 {
                let day = first_day() + Duration::days(offset);
                let arrived: i64 = arrivals
                    .iter()
                    .filter(|(date, _)| *date <= day)
                    .map(|(_, milli)| milli)
                    .sum();
                let left: i64 = departures
                    .iter()
                    .filter(|(date, _, _)| *date <= day)
                    .map(|(_, _, milli)| milli)
                    .sum();
                assert!(
                    arrived - left >= 0,
                    "{}: seed {seed}: stock on {day} is {}",
                    app.engine,
                    arrived - left
                );
            }
        }
    }
}
