mod common;

use common::bakery::{add, bakery, input};
use common::{
    TestApp, assert_error, cancelled, category_id, created, engines, engines_at, get, operations,
    patch, spawn_app,
};
use serde_json::{Value, json};

async fn record_expense(app: &TestApp, token: &str, category: &str, date: &str) {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "category_id": category,
            "description": "Renta",
            "subtotal": 10_000,
            "tax": "exempt",
        }],
    });
    created(app, "/expenses", token, "operation", &body).await;
}

async fn five_operations(app: &TestApp, token: &str) {
    let category = category_id(app, token, "operating_expenses", "Renta").await;
    for date in [
        "2027-01-10",
        "2027-01-11",
        "2027-01-11",
        "2027-01-11",
        "2027-01-12",
    ] {
        record_expense(app, token, &category, date).await;
    }
}

fn ids(page: &Value) -> Vec<String> {
    page["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| operation["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn operations_next_cursor_walks_all_pages() {
    for app in engines().await {
        let token = app.owner_token().await;
        five_operations(&app, &token).await;
        let all = operations(&app, &token).await;
        assert_eq!(all.len(), 5, "{}", app.engine);

        let mut walked = Vec::new();
        let mut sizes = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let path = match &cursor {
                Some(cursor) => format!("/operations?limit=2&cursor={cursor}"),
                None => "/operations?limit=2".to_owned(),
            };
            let (status, page) = get(&app, &path, &token).await;
            assert_eq!(status, 200, "{}: {page}", app.engine);
            sizes.push(ids(&page).len());
            walked.extend(ids(&page));
            match page["next_cursor"].as_str() {
                Some(next) => {
                    let last = page["operations"].as_array().unwrap().last().unwrap();
                    let expected = format!(
                        "{}_{}",
                        last["date"].as_str().unwrap(),
                        last["id"].as_str().unwrap()
                    );
                    assert_eq!(next, expected, "{}", app.engine);
                    cursor = Some(next.to_owned());
                }
                None => {
                    assert!(page["next_cursor"].is_null(), "{}: {page}", app.engine);
                    break;
                }
            }
        }
        assert_eq!(sizes, [2, 2, 1], "{}", app.engine);
        let expected: Vec<String> = all
            .iter()
            .map(|operation| operation["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(walked, expected, "{}", app.engine);
    }
}

#[tokio::test]
async fn a_full_last_page_has_no_next_cursor() {
    for app in engines().await {
        let token = app.owner_token().await;
        five_operations(&app, &token).await;
        for path in [
            "/operations?limit=5",
            "/operations?limit=500",
            "/operations",
        ] {
            let (status, page) = get(&app, path, &token).await;
            assert_eq!(status, 200, "{}: {page}", app.engine);
            assert_eq!(ids(&page).len(), 5, "{} {path}", app.engine);
            assert!(
                page["next_cursor"].is_null(),
                "{} {path}: {page}",
                app.engine
            );
        }
        let (_, page) = get(&app, "/operations?limit=4", &token).await;
        assert_eq!(ids(&page).len(), 4, "{}", app.engine);
        assert!(page["next_cursor"].is_string(), "{}: {page}", app.engine);
    }
}

#[tokio::test]
async fn the_cursor_keeps_the_other_filters() {
    for app in engines().await {
        let token = app.owner_token().await;
        five_operations(&app, &token).await;
        let (_, first) = get(
            &app,
            "/operations?kind=expense&from=2027-01-11&to=2027-01-11&limit=2",
            &token,
        )
        .await;
        assert_eq!(ids(&first).len(), 2, "{}: {first}", app.engine);
        let cursor = first["next_cursor"].as_str().unwrap();
        let (status, second) = get(
            &app,
            &format!(
                "/operations?kind=expense&from=2027-01-11&to=2027-01-11&limit=2&cursor={cursor}"
            ),
            &token,
        )
        .await;
        assert_eq!(status, 200, "{}: {second}", app.engine);
        assert_eq!(ids(&second).len(), 1, "{}: {second}", app.engine);
        assert!(second["next_cursor"].is_null(), "{}: {second}", app.engine);
        assert!(!ids(&first).contains(&ids(&second)[0]), "{}", app.engine);
    }
}

#[tokio::test]
async fn bad_cursor_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        five_operations(&app, &token).await;
        let id = "0192f5a0-0000-7000-8000-000000000001";
        for cursor in [
            "garbage".to_owned(),
            String::new(),
            "_".to_owned(),
            "2027-01-11".to_owned(),
            format!("2027-01-11_{id}_{id}"),
            "2027-01-11_not-a-uuid".to_owned(),
            format!("2027-13-40_{id}"),
            format!("2027-1-5_{id}"),
            format!("27-01-11_{id}"),
            format!("12027-01-11_{id}"),
            format!("%2B12027-01-11_{id}"),
            format!("2027-01-11_{}", id.replace('-', "")),
            format!("2027-01-11_{}", id.to_uppercase()),
            format!("{id}_2027-01-11"),
        ] {
            assert_error(
                &app,
                get(&app, &format!("/operations?cursor={cursor}"), &token).await,
                422,
                "validation_error",
            );
        }
        let all = operations(&app, &token).await;
        let cursor = format!(
            "{}_{}",
            all[0]["date"].as_str().unwrap(),
            all[0]["id"].as_str().unwrap()
        );
        let (status, page) = get(&app, &format!("/operations?cursor={cursor}"), &token).await;
        assert_eq!(status, 200, "{}: {page}", app.engine);
        assert_eq!(ids(&page).len(), 4, "{}: {page}", app.engine);
    }
}

#[tokio::test]
async fn limit_501_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        for limit in ["501", "0", "-1", "abc", "1.5", "99999999999", ""] {
            assert_error(
                &app,
                get(&app, &format!("/operations?limit={limit}"), &token).await,
                422,
                "validation_error",
            );
        }
        for limit in ["1", "500"] {
            let (status, page) = get(&app, &format!("/operations?limit={limit}"), &token).await;
            assert_eq!(status, 200, "{}: {page}", app.engine);
        }
    }
}

async fn page(app: &TestApp, query: &str, token: &str) -> Value {
    let (status, page) = get(app, &format!("/operations?{query}"), token).await;
    assert_eq!(status, 200, "{}: {page}", app.engine);
    page
}

async fn made_in_detail(app: &TestApp, token: &str, id: &str, unit: &str) -> Value {
    let (status, body) = get(app, &format!("/operations/{id}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let line = &body["operation"]["lines"][0];
    assert_eq!(line["production_role"], "output", "{}", app.engine);
    json!({
        "product_id": line["product_id"],
        "name": line["description"],
        "quantity": line["quantity"],
        "unit": unit,
        "cost_base": line["cost_base"],
    })
}

#[tokio::test]
async fn production_rows_say_what_they_made() {
    for app in engines_at("2027-02-10".parse().unwrap()).await {
        let token = app.owner_token().await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let egg = add(&app, &token, "Huevo", "raw_material", "pza").await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let opening = json!({
            "date": "2027-01-01",
            "inventory": [
                { "product_id": flour, "quantity": "10", "cost_base": 10_000 },
                { "product_id": egg, "quantity": "30", "cost_base": 9_000 },
            ],
        });
        created(&app, "/opening", &token, "operation", &opening).await;
        let mut orders = Vec::new();
        for (date, quantity) in [
            ("2027-01-05", "10"),
            ("2027-01-06", "2"),
            ("2027-01-06", "3"),
        ] {
            let body = json!({
                "date": date, "product_id": cake, "quantity": quantity,
                "inputs": [input(&flour, "2", "kg"), input(&egg, "3", "pza")],
            });
            orders.push(created(&app, "/production-orders", &token, "operation", &body).await);
        }
        let correction = json!({
            "date": "2027-01-20", "lines": [{ "opening_line_no": 0, "cost_base": 20_000 }],
        });
        created(
            &app,
            "/opening/cost-corrections",
            &token,
            "operation",
            &correction,
        )
        .await;
        cancelled(&app, &token, &orders[1], "2027-02-03").await;
        let renamed = json!({ "name": "Pastel de vainilla" });
        let (status, body) = patch(&app, &format!("/products/{cake}"), &token, &renamed).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);

        let listed = page(&app, "kind=production", &token).await;
        let rows = listed["operations"].as_array().unwrap();
        let newest_first: Vec<&str> = orders
            .iter()
            .rev()
            .map(|order| order["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids(&listed), newest_first, "{}", app.engine);
        for (row, quantity) in rows.iter().zip(["3", "2", "10"]) {
            let expected = json!({
                "product_id": cake, "name": "Pastel", "quantity": quantity, "unit": "pza",
                "cost_base": 2_900,
            });
            assert_eq!(row["produced"], expected, "{}: {row}", app.engine);
            let id = row["id"].as_str().unwrap();
            let shown = made_in_detail(&app, &token, id, "pza").await;
            assert_eq!(row["produced"], shown, "{}", app.engine);
        }
        assert_eq!(rows[1]["status"], "cancelled", "{}", app.engine);

        let first = page(&app, "kind=production&limit=1", &token).await;
        assert_eq!(first["operations"], json!([rows[0]]), "{}", app.engine);
        let cursor = first["next_cursor"].as_str().unwrap();
        let rest = page(
            &app,
            &format!("kind=production&limit=2&cursor={cursor}"),
            &token,
        )
        .await;
        assert_eq!(
            rest["operations"],
            json!([rows[1], rows[2]]),
            "{}",
            app.engine
        );
        assert!(rest["next_cursor"].is_null(), "{}: {rest}", app.engine);
    }
}

#[tokio::test]
async fn other_kinds_have_no_produced() {
    for app in engines_at("2027-02-10".parse().unwrap()).await {
        let token = app.owner_token().await;
        let b = bakery(&app, &token).await;
        let body = json!({ "date": "2027-01-05", "product_id": b.cake, "quantity": "10" });
        let order = created(&app, "/production-orders", &token, "operation", &body).await;
        cancelled(&app, &token, &order, "2027-02-03").await;

        let all = operations(&app, &token).await;
        let with: Vec<(&str, bool)> = all
            .iter()
            .map(|row| {
                let has = row.as_object().unwrap().contains_key("produced");
                (row["kind"].as_str().unwrap(), has)
            })
            .collect();
        let expected = [
            ("cancellation", false),
            ("production", true),
            ("purchase", false),
        ];
        assert_eq!(with, expected, "{}", app.engine);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_produced() {
    let app = spawn_app().await;
    let token = app.owner_token().await;
    let (_, document) = get(&app, "/openapi.json", &token).await;
    let schemas = &document["components"]["schemas"];
    let produced = schemas["OperationDto"]["properties"]["produced"].to_string();
    assert!(
        produced.contains("#/components/schemas/ProducedDto"),
        "{produced}"
    );
    let made = &schemas["ProducedDto"];
    assert_eq!(
        made["required"],
        json!(["product_id", "name", "quantity", "unit", "cost_base"])
    );
    assert_eq!(made["properties"]["quantity"]["type"], "string", "{made}");
}
