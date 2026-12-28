mod common;

use std::collections::BTreeSet;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, cancelled, created, engines, engines_at, get, operations, post,
    product, stock, vat16,
};
use futures::future::join_all;
use serde_json::{Value, json};
use uuid::Uuid;

const NIL: &str = "00000000-0000-0000-0000-000000000000";

struct Sent {
    status: u16,
    replayed: Option<String>,
    body: Value,
}

impl Sent {
    fn id(&self) -> &str {
        assert_eq!(self.status, 201, "{}", self.body);
        self.body["operation"]["id"].as_str().unwrap()
    }

    fn error(self) -> (u16, Value) {
        assert_eq!(self.replayed, None);
        (self.status, self.body)
    }
}

async fn send(app: &TestApp, path: &str, token: &str, key: &str, body: &Value) -> Sent {
    let response = app
        .client
        .post(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .header("Idempotency-Key", key)
        .json(body)
        .send()
        .await
        .unwrap();
    Sent {
        status: response.status().as_u16(),
        replayed: response
            .headers()
            .get("Idempotency-Replayed")
            .map(|value| value.to_str().unwrap().to_owned()),
        body: response.json().await.unwrap(),
    }
}

fn new_key() -> String {
    Uuid::now_v7().to_string()
}

fn assert_replays(app: &TestApp, first: &Sent, second: &Sent) {
    assert_eq!(first.id(), second.id(), "{}", app.engine);
    assert_eq!(first.replayed, None, "{}", app.engine);
    assert_eq!(second.replayed.as_deref(), Some("true"), "{}", app.engine);
    assert_eq!(
        first.body["warnings"], second.body["warnings"],
        "{}",
        app.engine
    );
}

async fn stocked(app: &TestApp, token: &str, quantity: &str) -> String {
    let id = product(app, token, "Router", false).await;
    let purchase = json!({
        "date": "2027-01-10",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": id, "quantity": quantity, "unit_price": 100_000, "tax": "exempt" }],
    });
    created(app, "/purchases", token, "operation", &purchase).await;
    id
}

fn sale(product_id: &str, quantity: &str) -> Value {
    json!({
        "date": "2027-02-01",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": quantity, "unit_price": 180_000, "tax": vat16() }],
    })
}

fn withdrawal(account_id: &str) -> Value {
    json!({ "date": "2027-02-01", "money_account_id": account_id, "amount": 5_000 })
}

async fn count(app: &TestApp, token: &str, kind: &str) -> usize {
    let (status, body) = get(app, &format!("/operations?kind={kind}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operations"].as_array().unwrap().len()
}

#[tokio::test]
async fn retry_returns_the_same_operation() {
    for app in engines().await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "1").await;
        let (body, key) = (sale(&router, "1"), new_key());
        let first = send(&app, "/sales", &token, &key, &body).await;
        let second = send(&app, "/sales", &token, &key, &body).await;
        assert_replays(&app, &first, &second);
        assert_eq!(first.body, second.body, "{}", app.engine);
        assert_eq!(count(&app, &token, "sale").await, 1, "{}", app.engine);
        assert_eq!(stock(&app, &token, &router).await, ("0".to_owned(), 0));

        let cash = account(&app, &token, "Caja", "MXN").await;
        let (body, key) = (withdrawal(&cash), new_key());
        let first = send(&app, "/owner-withdrawals", &token, &key, &body).await;
        assert_eq!(first.body["warnings"][0]["code"], "negative_balance");
        let deposit =
            json!({ "date": "2027-02-01", "money_account_id": cash, "amount": 1_000_000 });
        created(&app, "/owner-contributions", &token, "operation", &deposit).await;
        let second = send(&app, "/owner-withdrawals", &token, &key, &body).await;
        assert_replays(&app, &first, &second);
    }
}

#[tokio::test]
async fn same_key_other_body_is_refused() {
    for app in engines().await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "5").await;
        let key = new_key();
        send(&app, "/sales", &token, &key, &sale(&router, "1"))
            .await
            .id();
        let other = send(&app, "/sales", &token, &key, &sale(&router, "2")).await;
        assert_error(&app, other.error(), 409, "idempotency_key_reused");
        let path = send(&app, "/purchases", &token, &key, &sale(&router, "1")).await;
        assert_error(&app, path.error(), 409, "idempotency_key_reused");
        assert_eq!(operations(&app, &token).await.len(), 2, "{}", app.engine);
    }
}

#[tokio::test]
async fn same_key_other_user_is_refused() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let router = stocked(&app, &owner, "5").await;
        let (body, key) = (sale(&router, "1"), new_key());
        let first = send(&app, "/sales", &owner, &key, &body).await;
        let other = send(&app, "/sales", &bookkeeper, &key, &body).await.error();
        assert_eq!(other.1.as_object().unwrap().len(), 2, "{}", other.1);
        assert!(!other.1.to_string().contains(first.id()), "{}", other.1);
        assert_error(&app, other, 409, "idempotency_key_reused");
        let refused = send(&app, "/sales", &viewer, &key, &body).await;
        assert_error(&app, refused.error(), 403, "forbidden");
        let refused = send(&app, "/sales", "unknown", &key, &body).await;
        assert_error(&app, refused.error(), 401, "unauthenticated");
    }
}

#[tokio::test]
async fn refused_request_leaves_the_key_free() {
    for app in engines().await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "1").await;
        let key = new_key();
        let refused = send(&app, "/sales", &token, &key, &sale(&router, "2")).await;
        assert_error(&app, refused.error(), 409, "insufficient_stock");
        let recorded = send(&app, "/sales", &token, &key, &sale(&router, "1")).await;
        assert_eq!(recorded.replayed, None, "{}", app.engine);
        recorded.id();
    }
}

#[tokio::test]
async fn simultaneous_retries_record_once() {
    for app in engines().await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "1").await;
        let (body, key) = (sale(&router, "1"), new_key());
        let sent = join_all((0..8).map(|_| send(&app, "/sales", &token, &key, &body))).await;
        let ids: BTreeSet<&str> = sent.iter().map(Sent::id).collect();
        assert_eq!(ids.len(), 1, "{}", app.engine);
        let recorded = sent.iter().filter(|sent| sent.replayed.is_none()).count();
        assert_eq!(recorded, 1, "{}", app.engine);
        assert_eq!(count(&app, &token, "sale").await, 1, "{}", app.engine);
        assert_eq!(stock(&app, &token, &router).await, ("0".to_owned(), 0));
    }
}

#[tokio::test]
async fn retried_cancellation_returns_the_cancellation() {
    for app in engines_at(NaiveDate::from_ymd_opt(2027, 3, 15).unwrap()).await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "1").await;
        let (body, key) = (sale(&router, "1"), new_key());
        let sold = send(&app, "/sales", &token, &key, &body).await;
        let path = format!("/operations/{}/cancel", sold.id());
        let (request, cancel_key) = (json!({ "date": "2027-02-02" }), new_key());
        let first = send(&app, &path, &token, &cancel_key, &request).await;
        assert_eq!(first.body["operation"]["kind"], "cancellation");

        let close = json!({ "through": "2027-02-28" });
        let (status, closed) = post(&app, "/periods/close", &token, &close).await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);

        let second = send(&app, &path, &token, &cancel_key, &request).await;
        assert_replays(&app, &first, &second);
        let again = send(&app, "/sales", &token, &key, &body).await;
        assert_replays(&app, &sold, &again);
        assert_eq!(again.body["operation"]["status"], "cancelled");
        assert_eq!(count(&app, &token, "cancellation").await, 1);
    }
}

#[tokio::test]
async fn retried_opening_returns_the_opening() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let body = json!({
            "date": "2027-01-01",
            "money": [{ "money_account_id": cash, "amount": 10_000 }],
        });
        let key = new_key();
        let first = send(&app, "/opening", &token, &key, &body).await;
        let second = send(&app, "/opening", &token, &key, &body).await;
        assert_replays(&app, &first, &second);
    }
}

#[tokio::test]
async fn retried_disposal_names_only_its_own_depreciation() {
    for app in engines().await {
        let token = app.owner_token().await;
        let purchase = json!({
            "date": "2027-01-10",
            "name": "Laptop",
            "category": "computer",
            "subtotal": 1_200_000,
            "tax": "exempt",
            "currency": "MXN",
            "in_service_date": "2027-01-10",
            "payment": { "type": "credit" },
        });
        created(&app, "/fixed-assets", &token, "operation", &purchase).await;
        let (_, assets) = get(&app, "/fixed-assets", &token).await;
        let id = assets["fixed_assets"][0]["id"].as_str().unwrap().to_owned();
        let path = format!("/fixed-assets/{id}/disposal");
        let undone = json!({ "date": "2027-03-10" });
        let disposal = created(&app, &path, &token, "operation", &undone).await;
        cancelled(&app, &token, &disposal, "2027-03-10").await;

        let (body, key) = (json!({ "date": "2027-05-10" }), new_key());
        let first = send(&app, &path, &token, &key, &body).await;
        let posted = first.body["depreciation_operation_ids"].as_array().unwrap();
        assert_eq!(posted.len(), 2, "{}: {}", app.engine, first.body);
        let second = send(&app, &path, &token, &key, &body).await;
        assert_replays(&app, &first, &second);
        assert_eq!(first.body, second.body, "{}", app.engine);
    }
}

const POSTS_THAT_DO_NOT_RECORD: [&str; 9] = [
    "/api/v1/setup",
    "/api/v1/auth/login",
    "/api/v1/auth/logout",
    "/api/v1/users",
    "/api/v1/categories",
    "/api/v1/contacts",
    "/api/v1/money-accounts",
    "/api/v1/products",
    "/api/v1/periods/close",
];

fn header_of(operation: &Value) -> Option<&Value> {
    operation["parameters"]
        .as_array()?
        .iter()
        .find(|parameter| parameter["name"] == "Idempotency-Key")
}

#[tokio::test]
async fn every_recording_route_documents_the_header() {
    for app in engines().await {
        let token = app.owner_token().await;
        let (_, document) = get(&app, "/openapi.json", &token).await;
        let paths = document["paths"].as_object().unwrap();
        for path in POSTS_THAT_DO_NOT_RECORD {
            assert!(paths[path]["post"].is_object(), "{path}");
        }
        let mut recording = 0;
        for (path, methods) in paths {
            for (method, operation) in methods.as_object().unwrap() {
                let records =
                    method == "post" && !POSTS_THAT_DO_NOT_RECORD.contains(&path.as_str());
                let header = header_of(operation);
                assert_eq!(header.is_some(), records, "{method} {path}");
                let Some(header) = header else { continue };
                recording += 1;
                assert_eq!(header["in"], "header", "{path}");
                assert_eq!(header["required"], false, "{path}");
                let answers = &operation["responses"];
                let replayed = &answers["201"]["headers"]["Idempotency-Replayed"];
                assert_eq!(replayed["schema"]["type"], "boolean", "{path}");
                let conflict = answers["409"]["description"].as_str().unwrap();
                assert!(conflict.contains("`idempotency_key_reused`"), "{path}");
                let path = path.strip_prefix("/api/v1").unwrap().replace("{id}", NIL);
                let bad = send(&app, &path, &token, "not-a-uuid", &json!({})).await;
                let message = bad.body["message"].as_str().unwrap().to_owned();
                assert!(message.contains("Idempotency-Key"), "{path}: {message}");
                assert_error(&app, bad.error(), 422, "validation_error");
            }
        }
        assert!(recording >= 19, "{}: {recording}", app.engine);
    }
}

#[tokio::test]
async fn without_a_key_nothing_changes() {
    for app in engines().await {
        let token = app.owner_token().await;
        let router = stocked(&app, &token, "3").await;
        let body = sale(&router, "1");
        let mut ids = BTreeSet::new();
        for _ in 0..2 {
            let response = app
                .client
                .post(app.url("/api/v1/sales"))
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 201, "{}", app.engine);
            assert!(!response.headers().contains_key("Idempotency-Replayed"));
            let sold: Value = response.json().await.unwrap();
            ids.insert(sold["operation"]["id"].as_str().unwrap().to_owned());
        }
        assert_eq!(ids.len(), 2, "{}", app.engine);
        assert_eq!(count(&app, &token, "sale").await, 2, "{}", app.engine);
    }
}
