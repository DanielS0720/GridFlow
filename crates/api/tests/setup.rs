mod common;

use common::{TestApp, spawn_app};
use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS, verify_password};
use gridflow_store::Role;
use reqwest::Response;
use serde_json::{Value, json};

fn payload() -> Value {
    json!({
        "business_name": "Acme Supplies",
        "base_currency": "MXN",
        "username": "daniel",
        "display_name": "Daniel Suarez",
        "password": "correct horse battery",
    })
}

fn with(field: &str, value: Value) -> Value {
    let mut body = payload();
    body[field] = value;
    body
}

async fn post_setup(app: &TestApp, body: &Value) -> Response {
    app.client
        .post(app.url("/api/v1/setup"))
        .json(body)
        .send()
        .await
        .unwrap()
}

async fn health_initialized(app: &TestApp) -> bool {
    let body: Value = app
        .client
        .get(app.url("/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["initialized"].as_bool().unwrap()
}

async fn assert_validation_error(response: Response) {
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "validation_error");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[tokio::test]
async fn setup_creates_the_owner_and_initializes_the_business() {
    let app = spawn_app().await;
    assert!(!health_initialized(&app).await);
    let response = post_setup(&app, &payload()).await;
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.unwrap();
    let user = body["user"].as_object().unwrap();
    let mut keys: Vec<&str> = user.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "active",
            "created_at",
            "display_name",
            "id",
            "role",
            "username"
        ]
    );
    assert_eq!(user["username"], "daniel");
    assert_eq!(user["display_name"], "Daniel Suarez");
    assert_eq!(user["role"], "owner");
    assert_eq!(user["active"], true);
    assert!(user["id"].is_string());
    assert!(user["created_at"].is_string());
    assert!(health_initialized(&app).await);
}

#[tokio::test]
async fn a_second_setup_is_a_conflict() {
    let app = spawn_app().await;
    assert_eq!(post_setup(&app, &payload()).await.status(), 201);
    let response = post_setup(&app, &with("username", json!("someone-else"))).await;
    assert_eq!(response.status(), 409);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "already_initialized");
}

#[tokio::test]
async fn two_concurrent_setups_create_exactly_one_owner() {
    let app = spawn_app().await;
    let first = payload();
    let second = with("username", json!("other-owner"));
    let (a, b) = tokio::join!(post_setup(&app, &first), post_setup(&app, &second));
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409]);
    let loser = if a.status() == 409 { a } else { b };
    let body: Value = loser.json().await.unwrap();
    assert_eq!(body["code"], "already_initialized");
    let users = app.store().list_users().await.unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].role, Role::Owner);
}

#[tokio::test]
async fn an_unknown_currency_is_rejected() {
    let app = spawn_app().await;
    assert_validation_error(post_setup(&app, &with("base_currency", json!("XXX"))).await).await;
    assert!(!health_initialized(&app).await);
}

#[tokio::test]
async fn passwords_outside_ten_to_128_characters_are_rejected() {
    let app = spawn_app().await;
    for password in [
        String::new(),
        "a".repeat(9),
        "ñ".repeat(9),
        "a".repeat(129),
        "ñ".repeat(129),
    ] {
        let response = post_setup(&app, &with("password", json!(password))).await;
        assert_validation_error(response).await;
    }
    assert!(!health_initialized(&app).await);
    let response = post_setup(&app, &with("password", json!("ñ".repeat(128)))).await;
    assert_eq!(response.status(), 201);
}

#[tokio::test]
async fn a_ten_character_password_is_accepted() {
    let app = spawn_app().await;
    let response = post_setup(&app, &with("password", json!("ñ".repeat(10)))).await;
    assert_eq!(response.status(), 201);
}

#[tokio::test]
async fn invalid_names_are_rejected() {
    let app = spawn_app().await;
    let cases = [
        ("business_name", json!("")),
        ("business_name", json!("   ")),
        ("business_name", json!("x".repeat(201))),
        ("display_name", json!("")),
        ("display_name", json!(" \t ")),
        ("display_name", json!("x".repeat(101))),
        ("username", json!("ab")),
        ("username", json!("  ab  ")),
        ("username", json!("x".repeat(33))),
        ("username", json!("has space")),
        ("username", json!("a@b.com")),
        ("username", json!("dañiel")),
        ("username", json!("")),
    ];
    for (field, value) in cases {
        let response = post_setup(&app, &with(field, value.clone())).await;
        assert_eq!(response.status(), 422, "{field} = {value}");
    }
    assert!(!health_initialized(&app).await);
}

#[tokio::test]
async fn name_boundaries_are_accepted() {
    let app = spawn_app().await;
    let mut body = payload();
    body["business_name"] = json!("x".repeat(200));
    body["display_name"] = json!("ñ".repeat(100));
    body["username"] = json!("a-b._0".repeat(5) + "xy");
    assert_eq!(body["username"].as_str().unwrap().len(), 32);
    assert_eq!(post_setup(&app, &body).await.status(), 201);
}

#[tokio::test]
async fn input_is_normalized_before_it_is_stored() {
    let app = spawn_app().await;
    let body = json!({
        "business_name": "  Acme Supplies  ",
        "base_currency": "mxn",
        "username": "  Daniel  ",
        "display_name": "  Daniel Suarez  ",
        "password": "correct horse battery",
    });
    let response = post_setup(&app, &body).await;
    assert_eq!(response.status(), 201);
    let created: Value = response.json().await.unwrap();
    assert_eq!(created["user"]["username"], "daniel");
    assert_eq!(created["user"]["display_name"], "Daniel Suarez");
    let settings = app.store().settings().await.unwrap();
    assert_eq!(settings.business_name, "Acme Supplies");
    assert_eq!(settings.base_currency.code(), "MXN");
}

#[tokio::test]
async fn the_stored_password_is_an_argon2id_hash_of_the_password() {
    let app = spawn_app().await;
    assert_eq!(post_setup(&app, &payload()).await.status(), 201);
    let (user, hash) = app
        .store()
        .credentials_by_username("daniel")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user.role, Role::Owner);
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    assert!(!hash.contains("correct horse battery"));
    assert!(verify_password("correct horse battery", &hash));
    assert!(!verify_password("wrong horse battery", &hash));
}

#[tokio::test]
async fn malformed_json_is_a_json_validation_error() {
    let app = spawn_app().await;
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .header("content-type", "application/json")
        .body("{ not json")
        .send()
        .await
        .unwrap();
    assert_validation_error(response).await;
}

#[tokio::test]
async fn missing_fields_and_wrong_types_are_json_validation_errors() {
    let app = spawn_app().await;
    let mut missing = payload();
    missing.as_object_mut().unwrap().remove("password");
    assert_validation_error(post_setup(&app, &missing).await).await;
    assert_validation_error(post_setup(&app, &with("username", json!(42))).await).await;
    assert_validation_error(post_setup(&app, &json!({})).await).await;
}

#[tokio::test]
async fn a_body_without_a_json_content_type_is_a_json_validation_error() {
    let app = spawn_app().await;
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .header("content-type", "text/plain")
        .body(payload().to_string())
        .send()
        .await
        .unwrap();
    assert_validation_error(response).await;
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .send()
        .await
        .unwrap();
    assert_validation_error(response).await;
}

#[tokio::test]
async fn the_wrong_method_on_a_known_route_is_a_json_method_not_allowed() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/api/v1/setup"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    assert_eq!(response.headers()["allow"], "POST");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "method_not_allowed");
    assert!(body["message"].is_string());
    let response = app
        .client
        .post(app.url("/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
}

#[tokio::test]
async fn the_openapi_document_describes_the_setup_route() {
    let app = spawn_app().await;
    let spec: Value = app
        .client
        .get(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let operation = &spec["paths"]["/api/v1/setup"]["post"];
    assert!(operation["requestBody"].is_object());
    for status in ["201", "409", "422"] {
        assert!(operation["responses"][status].is_object(), "{status}");
    }
    let password = &spec["components"]["schemas"]["SetupRequest"]["properties"]["password"];
    assert_eq!(password["minLength"], MIN_PASSWORD_CHARS);
    assert_eq!(password["maxLength"], MAX_PASSWORD_CHARS);
    assert!(!spec.to_string().contains("password_hash"));
}
