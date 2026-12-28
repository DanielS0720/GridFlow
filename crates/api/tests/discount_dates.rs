mod common;

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use common::bakery::{add, input};
use common::{
    TestApp, assert_error, cancel, cancelled, check_inventory_on_every_day, created, engines_at,
    get, net, operations, post, product, stock,
};
use serde_json::{Value, json};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

const AT_DATE: &str = "insufficient_stock_at_date";
const UNIT_AT_DATE: &str = "serial_unavailable_at_date";

struct Shop {
    app: TestApp,
    token: String,
    flour: String,
    bread: String,
    phone: String,
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

async fn shops() -> Vec<Shop> {
    let mut all = Vec::new();
    for app in engines_at(day("2027-12-31")).await {
        let token = app.owner_token().await;
        all.push(Shop {
            flour: add(&app, &token, "Flour", "raw_material", "kg").await,
            bread: add(&app, &token, "Bread", "finished_good", "pza").await,
            phone: product(&app, &token, "Phone", true).await,
            app,
            token,
        });
    }
    all
}

fn document(date: &str, product_id: &str, quantity: &str, price: i64, serials: &[&str]) -> Value {
    let mut line = json!({
        "product_id": product_id, "quantity": quantity, "unit_price": price, "tax": "exempt",
    });
    if !serials.is_empty() {
        line["serials"] = json!(serials);
    }
    json!({
        "date": date, "currency": "MXN", "payment": { "type": "credit" }, "lines": [line],
    })
}

fn discount(date: &str, purchase: &Value, subtotal: i64) -> Value {
    json!({
        "date": date, "operation_id": purchase["id"],
        "lines": [{ "source_line_no": 0, "subtotal": subtotal }],
    })
}

fn supplier_return(date: &str, purchase: &Value, quantity: &str, serials: &[&str]) -> Value {
    let mut line = json!({ "source_line_no": 0, "quantity": quantity });
    if !serials.is_empty() {
        line["serials"] = json!(serials);
    }
    json!({ "date": date, "purchase_id": purchase["id"], "lines": [line] })
}

fn customer_return(date: &str, sale: &Value, quantity: &str, serials: &[&str]) -> Value {
    let mut line = json!({ "source_line_no": 0, "quantity": quantity });
    if !serials.is_empty() {
        line["serials"] = json!(serials);
    }
    json!({ "date": date, "sale_id": sale["id"], "lines": [line] })
}

fn shrinkage(date: &str, product_id: &str, quantity: &str, serials: &[&str]) -> Value {
    let mut line = json!({
        "product_id": product_id, "kind": "shrinkage", "direction": "out", "quantity": quantity,
    });
    if !serials.is_empty() {
        line["serials"] = json!(serials);
    }
    json!({ "date": date, "lines": [line] })
}

impl Shop {
    async fn record(&self, path: &str, body: &Value) -> Value {
        created(&self.app, path, &self.token, "operation", body).await
    }

    async fn buy_flour(&self, date: &str, price: i64) -> Value {
        let body = document(date, &self.flour, "10", price, &[]);
        self.record("/purchases", &body).await
    }

    async fn buy_phone(&self, date: &str, serial: &str) -> Value {
        let body = document(date, &self.phone, "1", 100_000, &[serial]);
        self.record("/purchases", &body).await
    }

    async fn sell(&self, date: &str, quantity: &str) -> Value {
        let body = document(date, &self.flour, quantity, 20_000, &[]);
        self.record("/sales", &body).await
    }

    async fn sell_phone(&self, date: &str, serial: &str) -> Value {
        let body = document(date, &self.phone, "1", 200_000, &[serial]);
        self.record("/sales", &body).await
    }

    async fn discounted(&self, date: &str, purchase: &Value, subtotal: i64) -> Value {
        self.record("/purchase-discounts", &discount(date, purchase, subtotal))
            .await
    }

    fn bake(&self, date: &str, flour: &str) -> Value {
        json!({
            "date": date, "product_id": self.bread, "quantity": "1",
            "inputs": [input(&self.flour, flour, "kg")],
        })
    }

    async fn refused(&self, path: &str, body: &Value, code: &str) -> String {
        let before = operations(&self.app, &self.token).await;
        let answer = post(&self.app, path, &self.token, body).await;
        assert_error(&self.app, answer.clone(), 409, code);
        assert_eq!(operations(&self.app, &self.token).await, before);
        answer.1["message"].as_str().unwrap().to_owned()
    }

    async fn no_exit_of_flour(&self, date: &str, purchase: &Value, changed: &str) {
        for (path, body) in [
            ("/sales", document(date, &self.flour, "4", 20_000, &[])),
            ("/sales", document(date, &self.flour, "10", 20_000, &[])),
            (
                "/inventory-adjustments",
                shrinkage(date, &self.flour, "4", &[]),
            ),
            ("/production-orders", self.bake(date, "4")),
            (
                "/supplier-returns",
                supplier_return(date, purchase, "4", &[]),
            ),
        ] {
            let message = self.refused(path, &body, AT_DATE).await;
            let expected = format!(
                "insufficient stock for Flour on {date}: 0 available; some of its goods cannot \
                 be used before {changed}, as a purchase discount or a cost correction changed \
                 their cost"
            );
            assert_eq!(message, expected, "{path}");
        }
    }

    async fn no_exit_of_phone(&self, date: &str, purchase: &Value, changed: &str) {
        let serials = ["A"];
        for (path, body) in [
            (
                "/sales",
                document(date, &self.phone, "1", 200_000, &serials),
            ),
            (
                "/inventory-adjustments",
                shrinkage(date, &self.phone, "1", &serials),
            ),
            (
                "/supplier-returns",
                supplier_return(date, purchase, "1", &serials),
            ),
        ] {
            let message = self.refused(path, &body, AT_DATE).await;
            let expected = format!(
                "serial A of Phone cannot be used on {date}, nor on any day before {changed}, as a \
                 purchase discount or a cost correction changed its cost"
            );
            assert_eq!(message, expected, "{path}");
        }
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

    async fn on(&self, product_id: &str, date: &str) -> (i64, i64) {
        let id = Uuid::parse_str(product_id).unwrap();
        let mut reader = self.app.store().read_snapshot().await.unwrap();
        let rows = reader.stock_at(day(date)).await.unwrap();
        rows.iter()
            .find(|row| row.product_id == id)
            .map_or((0, 0), |row| (row.on_hand.milli() / 1_000, row.value_base))
    }

    async fn check(&self) {
        check_inventory_on_every_day(&self.app, day("2027-01-01"), day("2027-05-01")).await;
    }

    async fn reports_of(&self, month: u32) -> Vec<Value> {
        let mut found = Vec::new();
        for name in ["income-statement", "expenses", "sales", "inventory"] {
            let path = format!(
                "/reports/{name}?period=month&year=2027&month={month}&compare=none&lang=en"
            );
            let (status, body) = get(&self.app, &path, &self.token).await;
            assert_eq!(status, 200, "{}: {body}", self.app.engine);
            found.push(body);
        }
        found
    }
}

#[tokio::test]
async fn goods_discounted_later_do_not_leave_before_the_discount() {
    for shop in shops().await {
        let bought = shop.buy_flour("2027-01-05", 10_000).await;
        shop.discounted("2027-03-10", &bought, 70_000).await;
        for date in ["2027-02-10", "2027-03-09"] {
            shop.no_exit_of_flour(date, &bought, "2027-03-10").await;
        }
        assert_eq!(shop.on(&shop.flour, "2027-02-28").await, (10, 100_000));
        let sold = shop.sell("2027-03-10", "4").await;
        assert_eq!(net(&sold, "cost_of_sales"), 12_000);
        let sold = shop.sell("2027-03-11", "6").await;
        assert_eq!(net(&sold, "cost_of_sales"), 18_000);
        shop.check().await;
    }
}

#[tokio::test]
async fn an_exit_before_a_discount_takes_other_goods() {
    for shop in shops().await {
        let first = shop.buy_flour("2027-01-05", 10_000).await;
        shop.buy_flour("2027-01-06", 12_000).await;
        shop.discounted("2027-03-10", &first, 70_000).await;
        let sold = shop.sell("2027-02-10", "4").await;
        assert_eq!(net(&sold, "cost_of_sales"), 48_000);
        let made = shop
            .record("/production-orders", &shop.bake("2027-02-11", "1"))
            .await;
        assert_eq!(net(&made, "inventory"), 0);
        assert_eq!(stock(&shop.app, &shop.token, &shop.bread).await.1, 12_000);
        let body = document("2027-02-12", &shop.flour, "6", 20_000, &[]);
        let message = shop.refused("/sales", &body, AT_DATE).await;
        assert!(message.contains(": 5 available; "), "{message}");
        assert_eq!(shop.on(&shop.flour, "2027-02-28").await, (15, 160_000));
        assert_eq!(shop.on(&shop.flour, "2027-03-10").await, (15, 90_000));
        shop.check().await;
    }
}

#[tokio::test]
async fn a_refusal_does_not_promise_a_date_for_the_whole_exit() {
    for shop in shops().await {
        let first = shop.buy_flour("2027-01-05", 10_000).await;
        shop.discounted("2027-03-10", &first, 70_000).await;
        shop.buy_flour("2027-04-01", 10_000).await;
        for (date, expected) in [
            (
                "2027-02-10",
                "insufficient stock for Flour on 2027-02-10: 0 available; some of its goods \
                 cannot be used before 2027-03-10, as a purchase discount or a cost correction \
                 changed their cost",
            ),
            (
                "2027-03-10",
                "insufficient stock for Flour on 2027-03-10: 10 available",
            ),
        ] {
            let body = document(date, &shop.flour, "15", 20_000, &[]);
            assert_eq!(shop.refused("/sales", &body, AT_DATE).await, expected);
        }
        shop.sell("2027-04-01", "15").await;
        shop.check().await;
    }
}

#[tokio::test]
async fn goods_do_not_leave_while_a_cancelled_discount_was_in_force() {
    for shop in shops().await {
        let bought = shop.buy_flour("2027-01-05", 10_000).await;
        let less = shop.discounted("2027-02-10", &bought, 70_000).await;
        shop.close("2027-02-28").await;
        let before = shop.reports_of(2).await;
        shop.undo(&less, "2027-04-10").await;
        shop.no_exit_of_flour("2027-03-10", &bought, "2027-04-10")
            .await;
        shop.cancel_refused(&bought, "2027-03-10", AT_DATE).await;
        assert_eq!(shop.on(&shop.flour, "2027-03-31").await, (10, 30_000));
        let sold = shop.sell("2027-04-10", "10").await;
        assert_eq!(net(&sold, "cost_of_sales"), 100_000);
        shop.check().await;
        shop.undo(&sold, "2027-04-10").await;
        shop.undo(&bought, "2027-04-10").await;
        assert_eq!(shop.on(&shop.flour, "2027-04-10").await, (0, 0));
        shop.check().await;
        assert_eq!(shop.reports_of(2).await, before);
    }
}

#[tokio::test]
async fn a_discount_dated_before_its_goods_came_back_goes_to_cost_of_sales() {
    for shop in shops().await {
        let bought = shop.buy_flour("2027-01-05", 10_000).await;
        let sold = shop.sell("2027-01-10", "4").await;
        shop.close("2027-01-31").await;
        shop.undo(&sold, "2027-03-20").await;
        let less = shop.discounted("2027-02-10", &bought, 70_000).await;
        assert_eq!(net(&less, "cost_of_sales"), -70_000);
        assert_eq!(net(&less, "inventory"), 0);
        assert_eq!(shop.on(&shop.flour, "2027-02-28").await, (6, 60_000));
        let less = shop.discounted("2027-03-20", &bought, 20_000).await;
        assert_eq!(net(&less, "cost_of_sales"), 0);
        assert_eq!(net(&less, "inventory"), -20_000);
        assert_eq!(shop.on(&shop.flour, "2027-03-20").await, (10, 80_000));
        shop.check().await;
    }
}

#[tokio::test]
async fn units_follow_the_same_rules() {
    for shop in shops().await {
        let bought = shop.buy_phone("2027-01-05", "A").await;
        shop.buy_phone("2027-01-05", "C").await;
        let less = shop.discounted("2027-03-10", &bought, 70_000).await;
        shop.no_exit_of_phone("2027-02-10", &bought, "2027-03-10")
            .await;
        assert_eq!(shop.on(&shop.phone, "2027-02-28").await, (2, 200_000));
        shop.close("2027-03-31").await;
        shop.undo(&less, "2027-04-20").await;
        shop.no_exit_of_phone("2027-04-10", &bought, "2027-04-20")
            .await;
        shop.cancel_refused(&bought, "2027-04-10", AT_DATE).await;
        let sold = shop.sell_phone("2027-04-20", "A").await;
        assert_eq!(net(&sold, "cost_of_sales"), 100_000);
        shop.check().await;

        let other = shop.buy_phone("2027-04-01", "B").await;
        let sold = shop.sell_phone("2027-04-05", "B").await;
        let back = customer_return("2027-04-15", &sold, "1", &["B"]);
        shop.record("/customer-returns", &back).await;
        let less = shop.discounted("2027-04-10", &other, 30_000).await;
        assert_eq!(net(&less, "cost_of_sales"), -30_000);
        let less = shop.discounted("2027-04-15", &other, 30_000).await;
        assert_eq!(net(&less, "inventory"), -30_000);
        shop.check().await;
    }
}

#[tokio::test]
async fn a_discount_is_not_cancelled_while_its_goods_were_away() {
    for shop in shops().await {
        let flour = shop.buy_flour("2027-01-05", 10_000).await;
        let phone = shop.buy_phone("2027-01-05", "A").await;
        let on_flour = shop.discounted("2027-02-10", &flour, 70_000).await;
        let on_phone = shop.discounted("2027-02-10", &phone, 70_000).await;
        let flour_sold = shop.sell("2027-02-15", "10").await;
        let phone_sold = shop.sell_phone("2027-02-15", "A").await;
        shop.close("2027-02-28").await;
        shop.undo(&flour_sold, "2027-04-05").await;
        shop.undo(&phone_sold, "2027-04-05").await;
        shop.cancel_refused(&on_flour, "2027-03-20", AT_DATE).await;
        shop.cancel_refused(&on_phone, "2027-03-20", UNIT_AT_DATE)
            .await;
        shop.undo(&on_flour, "2027-04-05").await;
        shop.undo(&on_phone, "2027-04-05").await;
        assert_eq!(shop.on(&shop.flour, "2027-04-04").await, (0, 0));
        assert_eq!(shop.on(&shop.flour, "2027-04-05").await, (10, 100_000));
        shop.check().await;
    }
}

#[tokio::test]
async fn discounts_that_overlap_never_leave_a_negative_cost() {
    for shop in shops().await {
        let bought = shop.buy_flour("2027-01-05", 10_000).await;
        let first = shop.discounted("2027-02-10", &bought, 70_000).await;
        shop.close("2027-02-28").await;
        shop.undo(&first, "2027-04-10").await;
        let over = shop.discounted("2027-03-10", &bought, 40_000).await;
        assert_eq!(net(&over, "cost_of_sales"), -40_000);
        let within = shop.discounted("2027-03-10", &bought, 30_000).await;
        assert_eq!(net(&within, "inventory"), -30_000);
        assert_eq!(shop.on(&shop.flour, "2027-03-10").await, (10, 0));
        assert_eq!(shop.on(&shop.flour, "2027-04-10").await, (10, 70_000));
        let later = shop.discounted("2027-04-20", &bought, 10_000).await;
        shop.undo(&within, "2027-03-10").await;
        assert_eq!(shop.on(&shop.flour, "2027-04-20").await, (10, 90_000));
        shop.undo(&later, "2027-04-20").await;
        shop.check().await;
    }
}

#[tokio::test]
async fn books_already_affected_keep_their_reports_and_are_corrected_by_hand() {
    let shop = shops().await.remove(0);
    let bought = shop.buy_flour("2027-01-05", 10_000).await;
    shop.discounted("2027-03-10", &bought, 70_000).await;
    let sold = shop.sell("2027-03-10", "10").await;
    let options = SqliteConnectOptions::new().filename(shop.app.sqlite_path());
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    for sql in [
        "UPDATE journal_entries SET entry_date = '2027-02-10'
         WHERE id = (SELECT journal_entry_id FROM operations WHERE kind = 'sale')",
        "UPDATE operations SET op_date = '2027-02-10' WHERE kind = 'sale'",
    ] {
        let done = sqlx::query(sql).execute(&mut conn).await.unwrap();
        assert_eq!(done.rows_affected(), 1);
    }
    conn.close().await.unwrap();
    assert_eq!(shop.on(&shop.flour, "2027-02-28").await, (0, 70_000));
    assert_eq!(shop.on(&shop.flour, "2027-03-10").await, (0, 0));

    shop.close("2027-02-28").await;
    let before = shop.reports_of(2).await;
    shop.undo(&sold, "2027-04-05").await;
    assert_eq!(shop.on(&shop.flour, "2027-04-05").await, (10, 30_000));
    let again = shop.sell("2027-04-05", "10").await;
    assert_eq!(net(&again, "cost_of_sales"), 30_000);
    assert_eq!(shop.on(&shop.flour, "2027-02-28").await, (0, 70_000));
    assert_eq!(shop.reports_of(2).await, before);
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

    fn pick<'a>(&mut self, from: &[&'a Value]) -> Option<&'a Value> {
        let bound = from.len() as u64;
        (bound > 0).then(|| from[self.next(bound) as usize])
    }
}

const REFUSALS: [&str; 7] = [
    "insufficient_stock",
    AT_DATE,
    "serial_unavailable",
    UNIT_AT_DATE,
    "layer_consumed",
    "has_dependents",
    "validation_error",
];

const EXPECTED: [&str; 18] = [
    "/purchase-discounts: inventory",
    "/purchase-discounts: cost of sales",
    "/sales: ok",
    "/sales: insufficient_stock_at_date",
    "/production-orders: ok",
    "/production-orders: insufficient_stock_at_date",
    "/inventory-adjustments: ok",
    "/inventory-adjustments: insufficient_stock_at_date",
    "/supplier-returns: ok",
    "/supplier-returns: insufficient_stock_at_date",
    "/customer-returns: ok",
    "/opening/cost-corrections: ok",
    "cancel purchase_discount: inventory",
    "cancel purchase_discount: layer_consumed",
    "cancel sale: ok",
    "cancel supplier_return: ok",
    "cancel purchase: ok",
    "cancel purchase: insufficient_stock_at_date",
];

impl Shop {
    async fn open(&self) -> Value {
        let body = json!({
            "date": "2027-01-01",
            "inventory": [{ "product_id": self.flour, "quantity": "5", "cost_base": 40_000 }],
        });
        self.record("/opening", &body).await
    }

    fn random_request(
        &self,
        random: &mut Seeded,
        date: &str,
        active: &[Value],
        bought: &mut u32,
    ) -> Option<(&'static str, Value)> {
        let of =
            |kind: &str| -> Vec<&Value> { active.iter().filter(|op| op["kind"] == kind).collect() };
        let quantity = (1 + random.next(5)).to_string();
        let unit = format!("S{}", random.next(u64::from(*bought).max(1)));
        let serial = [unit.as_str()];
        let since = |source: &Value| source["date"].as_str().unwrap().max(date).to_owned();
        let flour = random.next(3) > 0;
        let goods = |date: &str, price| {
            if flour {
                document(date, &self.flour, &quantity, price, &[])
            } else {
                document(date, &self.phone, "1", price, &serial)
            }
        };
        Some(match random.next(16) {
            0 | 1 if flour => {
                let price = 1_000 * (1 + random.next(20) as i64);
                (
                    "/purchases",
                    document(date, &self.flour, &quantity, price, &[]),
                )
            }
            0 | 1 => {
                let serial = format!("S{bought}");
                *bought += 1;
                (
                    "/purchases",
                    document(date, &self.phone, "1", 50_000, &[&serial]),
                )
            }
            2..=5 => {
                let purchase = random.pick(&of("purchase"))?;
                let whole = purchase["lines"][0]["subtotal"].as_i64().unwrap() as u64;
                let subtotal = 1 + random.next(whole / 2) as i64;
                (
                    "/purchase-discounts",
                    discount(&since(purchase), purchase, subtotal),
                )
            }
            6..=8 => ("/sales", goods(date, 90_000)),
            9 | 10 => ("/production-orders", self.bake(date, &quantity)),
            11 if flour => (
                "/inventory-adjustments",
                shrinkage(date, &self.flour, &quantity, &[]),
            ),
            11 => (
                "/inventory-adjustments",
                shrinkage(date, &self.phone, "1", &serial),
            ),
            12 | 13 => {
                let purchase = random.pick(&of("purchase"))?;
                let phone = purchase["lines"][0]["product_id"] == json!(self.phone);
                let body = if phone {
                    supplier_return(&since(purchase), purchase, "1", &serial)
                } else {
                    supplier_return(&since(purchase), purchase, &quantity, &[])
                };
                ("/supplier-returns", body)
            }
            14 => {
                let sale = random.pick(&of("sale"))?;
                let phone = sale["lines"][0]["product_id"] == json!(self.phone);
                let body = if phone {
                    customer_return(&since(sale), sale, "1", &serial)
                } else {
                    customer_return(&since(sale), sale, &quantity, &[])
                };
                ("/customer-returns", body)
            }
            _ => {
                let cost = random.next(80_000) as i64;
                let line = json!({ "opening_line_no": 0, "cost_base": cost });
                (
                    "/opening/cost-corrections",
                    json!({ "date": date, "lines": [line] }),
                )
            }
        })
    }

    async fn random_step(
        &self,
        random: &mut Seeded,
        open: NaiveDate,
        active: &mut Vec<Value>,
        bought: &mut u32,
    ) -> Option<String> {
        let days = (day("2027-03-31") - open).num_days() as u64 + 1;
        let date = (open + Duration::days(random.next(days) as i64)).to_string();
        let (name, (status, answer)) = if random.next(3) == 0 && !active.is_empty() {
            let at = random.next(active.len() as u64) as usize;
            let answer = cancel(&self.app, &self.token, &active[at], &date).await;
            let name = format!("cancel {}", active[at]["kind"].as_str().unwrap());
            if answer.0 == 201 {
                active.remove(at);
            }
            (name, answer)
        } else {
            let (path, body) = self.random_request(random, &date, active, bought)?;
            let answer = post(&self.app, path, &self.token, &body).await;
            if answer.0 == 201 {
                active.push(answer.1["operation"].clone());
            }
            (path.to_owned(), answer)
        };
        let outcome = if status == 201 {
            let operation = &answer["operation"];
            match name.contains("discount") {
                true if net(operation, "inventory") != 0 => "inventory",
                true => "cost of sales",
                false => "ok",
            }
        } else {
            let code = answer["code"].as_str().unwrap();
            assert!(REFUSALS.contains(&code), "{}: {answer}", self.app.engine);
            code
        };
        Some(format!("{name}: {outcome}"))
    }
}

#[tokio::test]
async fn no_day_has_value_without_goods_whatever_is_discounted() {
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for seed in [0, 17] {
        for shop in shops().await {
            shop.open().await;
            let mut random = Seeded(seed);
            let mut active = vec![shop.buy_flour("2027-01-05", 10_000).await];
            let mut bought = 0;
            let mut closed_months = Vec::new();
            for (open, closed, steps) in [
                ("2027-01-01", None, 40),
                ("2027-02-01", Some("2027-01-31"), 50),
                ("2027-03-01", Some("2027-02-28"), 50),
            ] {
                if let Some(through) = closed {
                    shop.close(through).await;
                    let month = closed_months.len() as u32 + 1;
                    closed_months.push(shop.reports_of(month).await);
                }
                for step in 1..=steps {
                    let outcome = shop
                        .random_step(&mut random, day(open), &mut active, &mut bought)
                        .await;
                    if let Some(outcome) = outcome {
                        *seen.entry(outcome).or_default() += 1;
                    }
                    if step % 20 == 0 || step == steps {
                        shop.check().await;
                    }
                }
            }
            for (month, before) in (1..).zip(closed_months) {
                assert_eq!(shop.reports_of(month).await, before, "seed {seed}: {month}");
            }
        }
    }
    for expected in EXPECTED {
        assert!(seen.contains_key(expected), "no {expected} in {seen:?}");
    }
}
