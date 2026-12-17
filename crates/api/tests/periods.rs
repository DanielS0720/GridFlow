mod common;

use std::time::Duration;

use chrono::{Datelike, NaiveDate, Utc};
use common::{TestApp, assert_error, created, engines, get, net, operations, post, vat16};
use serde_json::{Value, json};

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn month_end(year: i32, month: u32) -> String {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .unwrap()
        .pred_opt()
        .unwrap()
        .to_string()
}

fn laptop(date: &str) -> Value {
    json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "name": "Laptop",
        "category": "computer",
        "subtotal": 2_000_000,
        "tax": vat16(),
        "in_service_date": date,
    })
}

async fn buy_laptop(app: &TestApp, token: &str, date: &str) -> Value {
    created(app, "/fixed-assets", token, "operation", &laptop(date)).await
}

async fn service(app: &TestApp, token: &str) -> String {
    let body = json!({ "name": "Repair", "kind": "service", "unit": "hr" });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

fn sale(product_id: &str, date: &str) -> Value {
    json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product_id,
            "quantity": "1",
            "unit_price": 80_000,
            "tax": vat16(),
        }],
    })
}

async fn close(app: &TestApp, token: &str, through: &str) -> (u16, Value) {
    post(app, "/periods/close", token, &json!({ "through": through })).await
}

async fn closed_through(app: &TestApp, token: &str) -> Value {
    let (status, body) = get(app, "/settings", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["closed_through"].clone()
}

async fn operation(app: &TestApp, token: &str, id: &Value) -> Value {
    let (status, body) = get(app, &format!("/operations/{}", id.as_str().unwrap()), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operation"].clone()
}

async fn of_kind(app: &TestApp, token: &str, kind: &str) -> Vec<Value> {
    operations(app, token)
        .await
        .into_iter()
        .filter(|operation| operation["kind"] == kind)
        .collect()
}

async fn asset(app: &TestApp, token: &str, name: &str) -> Value {
    let (status, body) = get(app, "/fixed-assets", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["fixed_assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == name)
        .unwrap()
        .clone()
}

async fn assert_depreciation(
    app: &TestApp,
    token: &str,
    ids: &Value,
    purchase: &Value,
    expected: &[(&str, i64)],
) {
    let ids = ids.as_array().unwrap();
    assert_eq!(ids.len(), expected.len(), "{}: {ids:?}", app.engine);
    for (id, (date, amount)) in ids.iter().zip(expected) {
        let op = operation(app, token, id).await;
        assert_eq!(op["kind"], "depreciation", "{}", app.engine);
        assert_eq!(op["date"], *date);
        assert_eq!(op["status"], "active");
        assert_eq!(op["related_id"], purchase["id"]);
        assert_eq!(op["created_by"], purchase["created_by"]);
        assert_eq!(net(&op, "depreciation"), *amount);
        assert_eq!(net(&op, "accumulated_depreciation"), -*amount);
    }
}

async fn still_waiting(app: &TestApp, request: &mut (impl Future<Output = (u16, Value)> + Unpin)) {
    let early = tokio::time::timeout(Duration::from_millis(500), request).await;
    assert!(
        early.is_err(),
        "{}: the request did not wait: {early:?}",
        app.engine
    );
}

#[tokio::test]
async fn close_posts_depreciation_and_blocks_old_dates() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let bought = buy_laptop(&app, &token, "2023-01-10").await;

        let (status, response) = close(&app, &token, "2023-03-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(response["closed_through"], "2023-03-31");
        assert_depreciation(
            &app,
            &token,
            &response["depreciation_operations"],
            &bought,
            &[("2023-02-28", 50_000), ("2023-03-31", 50_000)],
        )
        .await;
        assert_eq!(closed_through(&app, &token).await, "2023-03-31");
        let after = asset(&app, &token, "Laptop").await;
        assert_eq!(after["accumulated_base"], 100_000, "{}", app.engine);
        assert_eq!(after["depreciated_through"], "2023-03-31");
        assert_eq!(after["book_value_base"], 1_900_000);
        assert_eq!(after["status"], "active");

        for date in ["2023-03-15", "2023-03-31", "2023-01-01"] {
            assert_error(
                &app,
                post(&app, "/sales", &token, &sale(&repair, date)).await,
                409,
                "period_closed",
            );
        }
        assert_eq!(operations(&app, &token).await.len(), 3, "{}", app.engine);
        let (status, april) = post(&app, "/sales", &token, &sale(&repair, "2023-04-01")).await;
        assert_eq!(status, 201, "{}: {april}", app.engine);

        let (status, response) = close(&app, &token, "2023-05-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_depreciation(
            &app,
            &token,
            &response["depreciation_operations"],
            &bought,
            &[("2023-04-30", 50_000), ("2023-05-31", 50_000)],
        )
        .await;
        assert_eq!(closed_through(&app, &token).await, "2023-05-31");
        assert_eq!(
            asset(&app, &token, "Laptop").await["accumulated_base"],
            200_000
        );
        assert_eq!(of_kind(&app, &token, "depreciation").await.len(), 4);
    }
}

#[tokio::test]
async fn close_skips_assets_with_nothing_to_depreciate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let (status, response) = close(&app, &token, "2023-01-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(response["depreciation_operations"], json!([]));
        assert_eq!(response["closed_through"], "2023-01-31");

        let mut tiny = laptop("2023-02-10");
        tiny["name"] = json!("Tiny");
        tiny["subtotal"] = json!(1_000);
        tiny["annual_rate_bp"] = json!(10_000);
        created(&app, "/fixed-assets", &token, "operation", &tiny).await;
        buy_laptop(&app, &token, "2023-02-11").await;
        let sold = asset(&app, &token, "Laptop").await;
        let (status, body) = post(
            &app,
            &format!("/fixed-assets/{}/disposal", sold["id"].as_str().unwrap()),
            &token,
            &json!({ "date": "2023-03-01" }),
        )
        .await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        let before = of_kind(&app, &token, "depreciation").await.len();

        let (status, response) = close(&app, &token, "2024-04-30").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        let ids = response["depreciation_operations"].as_array().unwrap();
        assert_eq!(ids.len(), 13, "{}", app.engine);
        let tiny = asset(&app, &token, "Tiny").await;
        for id in ids {
            let op = operation(&app, &token, id).await;
            assert_eq!(op["lines"][0]["fixed_asset_id"], tiny["id"]);
        }
        assert_eq!(tiny["accumulated_base"], 1_000);
        assert_eq!(tiny["book_value_base"], 0);
        assert_eq!(
            of_kind(&app, &token, "depreciation").await.len(),
            before + 13
        );
        assert_eq!(asset(&app, &token, "Laptop").await["status"], "disposed");

        let (status, response) = close(&app, &token, "2024-05-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(response["depreciation_operations"], json!([]));
        assert_eq!(closed_through(&app, &token).await, "2024-05-31");
    }
}

#[tokio::test]
async fn close_must_be_month_end_and_forward() {
    for app in engines().await {
        let token = app.owner_token().await;
        buy_laptop(&app, &token, "2023-01-10").await;
        for through in ["2023-03-30", "2023-03-01", "2024-02-28", "2023-12-30"] {
            assert_error(
                &app,
                close(&app, &token, through).await,
                422,
                "validation_error",
            );
        }
        for body in [
            json!({}),
            json!({ "through": null }),
            json!({ "through": "2023-02-29" }),
            json!({ "through": "March" }),
            json!({ "through": 20_230_331 }),
            json!({ "through": "2023-03-31", "extra": true }),
        ] {
            assert_error(
                &app,
                post(&app, "/periods/close", &token, &body).await,
                422,
                "validation_error",
            );
        }
        assert_eq!(closed_through(&app, &token).await, Value::Null);
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);

        let (status, response) = close(&app, &token, "2023-03-31").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(operations(&app, &token).await.len(), 3);
        for through in ["2023-03-31", "2023-02-28", "2022-12-31", "2023-03-30"] {
            assert_error(
                &app,
                close(&app, &token, through).await,
                422,
                "validation_error",
            );
        }
        assert_eq!(closed_through(&app, &token).await, "2023-03-31");
        assert_eq!(operations(&app, &token).await.len(), 3);

        let (status, response) = close(&app, &token, "2024-02-29").await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(closed_through(&app, &token).await, "2024-02-29");
    }
}

#[tokio::test]
async fn a_period_that_has_not_ended_cannot_be_closed() {
    for app in engines().await {
        let token = app.owner_token().await;
        buy_laptop(&app, &token, "2023-01-10").await;
        let today = Utc::now().date_naive();
        let next_month = if today.month() == 12 {
            month_end(today.year() + 1, 1)
        } else {
            month_end(today.year(), today.month() + 1)
        };
        for through in [next_month.as_str(), "2099-12-31", "9999-12-31"] {
            assert_error(
                &app,
                close(&app, &token, through).await,
                422,
                "validation_error",
            );
        }
        assert_eq!(closed_through(&app, &token).await, Value::Null);
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        assert_eq!(asset(&app, &token, "Laptop").await["accumulated_base"], 0);

        let through = today.with_day(1).unwrap().pred_opt().unwrap();
        let (status, response) = close(&app, &token, &through.to_string()).await;
        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_eq!(closed_through(&app, &token).await, through.to_string());
    }
}

#[tokio::test]
async fn bookkeeper_cannot_close() {
    for app in engines().await {
        let owner = app.owner_token().await;
        buy_laptop(&app, &owner, "2023-01-10").await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        for token in [&bookkeeper, &viewer] {
            assert_error(
                &app,
                close(&app, token, "2023-03-31").await,
                403,
                "forbidden",
            );
            assert_error(
                &app,
                post(&app, "/periods/close", token, &json!({})).await,
                403,
                "forbidden",
            );
        }
        assert_error(
            &app,
            close(&app, "nope", "2023-03-31").await,
            401,
            "unauthenticated",
        );
        assert_eq!(closed_through(&app, &owner).await, Value::Null);
        assert_eq!(operations(&app, &owner).await.len(), 1, "{}", app.engine);
    }
}

#[tokio::test]
async fn posting_racing_a_close() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        buy_laptop(&app, &token, "2022-12-10").await;
        let mut committed = 0;
        for month in 1..=5_u32 {
            let date = format!("2023-{month:02}-15");
            let through = month_end(2023, month);
            let body = sale(&repair, &date);
            let (sold, closed) = tokio::join!(
                post(&app, "/sales", &token, &body),
                close(&app, &token, &through)
            );
            assert_eq!(closed.0, 200, "{}: {closed:?}", app.engine);
            assert_eq!(closed.1["closed_through"], through.as_str());
            assert_eq!(
                closed.1["depreciation_operations"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            let dated: Vec<Value> = of_kind(&app, &token, "sale")
                .await
                .into_iter()
                .filter(|operation| operation["date"] == date.as_str())
                .collect();
            match sold.0 {
                201 => {
                    committed += 1;
                    assert_eq!(dated.len(), 1, "{}: {sold:?}", app.engine);
                    assert_eq!(dated[0]["id"], sold.1["operation"]["id"]);
                }
                409 => {
                    assert_eq!(sold.1["code"], "period_closed", "{}", app.engine);
                    assert!(dated.is_empty(), "{}: {dated:?}", app.engine);
                }
                other => panic!("{}: sale answered {other}: {sold:?}", app.engine),
            }
            assert_eq!(closed_through(&app, &token).await, through.as_str());
            assert_error(
                &app,
                post(&app, "/sales", &token, &sale(&repair, &date)).await,
                409,
                "period_closed",
            );
        }
        assert_eq!(
            of_kind(&app, &token, "sale").await.len(),
            committed,
            "{}",
            app.engine
        );
        assert_eq!(of_kind(&app, &token, "depreciation").await.len(), 5);
    }
}

#[tokio::test]
async fn a_close_waits_for_a_posting_in_flight() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bought = buy_laptop(&app, &token, "2023-01-10").await;
        let mut posting = app.store().begin().await.unwrap();
        posting.settings_for_posting().await.unwrap();

        let mut closing = Box::pin(close(&app, &token, "2023-03-31"));
        still_waiting(&app, &mut closing).await;
        posting.commit().await.unwrap();
        let (status, response) = closing.await;

        assert_eq!(status, 200, "{}: {response}", app.engine);
        assert_depreciation(
            &app,
            &token,
            &response["depreciation_operations"],
            &bought,
            &[("2023-02-28", 50_000), ("2023-03-31", 50_000)],
        )
        .await;
        assert_eq!(closed_through(&app, &token).await, "2023-03-31");
    }
}

#[tokio::test]
async fn a_posting_waits_for_a_close_in_flight() {
    for app in engines().await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        let mut closing = app.store().begin().await.unwrap();
        closing.lock_settings().await.unwrap();
        closing.set_closed_through(day("2023-03-31")).await.unwrap();

        let body = sale(&repair, "2023-03-15");
        let mut selling = Box::pin(post(&app, "/sales", &token, &body));
        still_waiting(&app, &mut selling).await;
        closing.commit().await.unwrap();

        assert_error(&app, selling.await, 409, "period_closed");
        assert_eq!(
            of_kind(&app, &token, "sale").await.len(),
            0,
            "{}",
            app.engine
        );
        let (status, april) = post(&app, "/sales", &token, &sale(&repair, "2023-04-15")).await;
        assert_eq!(status, 201, "{}: {april}", app.engine);
    }
}

#[tokio::test]
async fn concurrent_closes_do_not_duplicate_depreciation() {
    for app in engines().await {
        let token = app.owner_token().await;
        for _ in 0..6 {
            buy_laptop(&app, &token, "2023-01-10").await;
        }

        let (first, second) = tokio::join!(
            close(&app, &token, "2023-03-31"),
            close(&app, &token, "2023-03-31")
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 422], "{}: {first:?} {second:?}", app.engine);
        assert_eq!(of_kind(&app, &token, "depreciation").await.len(), 12);

        let (earlier, later) = tokio::join!(
            close(&app, &token, "2023-04-30"),
            close(&app, &token, "2023-05-31")
        );
        assert_eq!(later.0, 200, "{}: {later:?}", app.engine);
        assert!(
            matches!(earlier.0, 200 | 422),
            "{}: {earlier:?}",
            app.engine
        );
        assert_eq!(closed_through(&app, &token).await, "2023-05-31");
        assert_eq!(of_kind(&app, &token, "depreciation").await.len(), 24);
        let (_, body) = get(&app, "/fixed-assets", &token).await;
        for asset in body["fixed_assets"].as_array().unwrap() {
            assert_eq!(asset["accumulated_base"], 200_000, "{}", app.engine);
            assert_eq!(asset["depreciated_through"], "2023-05-31");
        }
    }
}

#[tokio::test]
async fn the_openapi_document_describes_period_close() {
    for app in engines().await {
        let document: Value = app
            .client
            .get(app.url("/api/v1/openapi.json"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let close = &document["paths"]["/api/v1/periods/close"]["post"];
        assert_eq!(close["tags"], json!(["periods"]), "{}", app.engine);
        assert_eq!(close["security"], json!([{ "bearer": [] }]));
        for status in ["200", "401", "403", "409", "422", "500"] {
            assert!(close["responses"][status].is_object(), "{status}");
        }
        assert_eq!(
            document["components"]["schemas"]["ClosePeriodRequest"]["required"],
            json!(["through"])
        );
        let mut fields: Vec<&str> =
            document["components"]["schemas"]["ClosePeriodResponse"]["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_str().unwrap())
                .collect();
        fields.sort_unstable();
        assert_eq!(fields, vec!["closed_through", "depreciation_operations"]);
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|t| t["name"] == "periods"));
    }
}
