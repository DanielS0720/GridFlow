mod common;

use common::spawn_app;
use gridflow_store::Store;
use gridflow_store_sqlite::SqliteStore;
use serde_json::Value;

#[tokio::test]
async fn health_reports_a_fresh_store_as_uninitialized() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["initialized"], false);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    let expected = SqliteStore::in_memory()
        .await
        .unwrap()
        .schema_version()
        .await
        .unwrap();
    assert!(expected >= 1);
    assert_eq!(body["schema_version"], expected);
}

#[tokio::test]
async fn docs_page_is_served_as_html() {
    let app = spawn_app().await;
    let response = app.client.get(app.url("/docs")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let content_type = response.headers()["content-type"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(content_type.starts_with("text/html"), "{content_type}");
}

#[tokio::test]
async fn openapi_document_lists_the_health_path() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let spec: Value = response.json().await.unwrap();
    assert!(spec["paths"]["/api/v1/health"]["get"].is_object());
}

#[tokio::test]
async fn unknown_api_route_is_a_json_not_found() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/api/v1/does-not-exist"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "not_found");
    assert!(body["message"].is_string());
}

#[tokio::test]
async fn the_wrong_method_on_the_openapi_document_is_a_json_method_not_allowed() {
    let app = spawn_app().await;
    let response = app
        .client
        .post(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    assert!(
        response.headers()["allow"]
            .to_str()
            .unwrap()
            .contains("GET")
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "method_not_allowed");
    assert!(body["message"].is_string());
}
