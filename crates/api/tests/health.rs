mod common;

use common::{engines, spawn_app};
use gridflow_store::Store;
use gridflow_store_sqlite::SqliteStore;
use serde_json::{Value, json};
use url::Url;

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
async fn health_lists_backup_only_on_sqlite() {
    for app in engines().await {
        let response = app
            .client
            .get(app.url("/api/v1/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{}", app.engine);
        let body: Value = response.json().await.unwrap();
        let expected = match app.engine {
            "postgres" => json!([]),
            _ => json!(["backup"]),
        };
        assert_eq!(body["capabilities"], expected, "{}", app.engine);
    }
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

fn attribute_values(html: &str, attribute: &str) -> Vec<String> {
    let needle = format!("{attribute}=\"");
    let mut values = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(&needle) {
        let after = &rest[start + needle.len()..];
        let end = after.find('"').unwrap();
        values.push(after[..end].to_owned());
        rest = &after[end..];
    }
    values
}

#[tokio::test]
async fn docs_without_a_trailing_slash_redirects_to_the_page() {
    let app = spawn_app().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client.get(app.url("/docs")).send().await.unwrap();
    assert!(response.status().is_redirection(), "{}", response.status());
    assert_eq!(response.headers()["location"], "/docs/");
}

#[tokio::test]
async fn docs_page_needs_no_internet() {
    let app = spawn_app().await;
    let page = Url::parse(&app.url("/docs/")).unwrap();
    let response = app.client.get(page.clone()).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let html = response.text().await.unwrap();
    let mut references = attribute_values(&html, "src");
    references.extend(attribute_values(&html, "href"));
    assert!(
        references
            .iter()
            .any(|reference| reference.ends_with(".js"))
    );
    assert!(
        references
            .iter()
            .any(|reference| reference.ends_with(".css"))
    );
    for reference in references {
        assert!(
            !reference.contains("http://") && !reference.contains("https://"),
            "{reference}"
        );
        let resource = app
            .client
            .get(page.join(&reference).unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(resource.status(), 200, "{reference}");
    }
}

#[tokio::test]
async fn swagger_validator_is_off() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/docs/swagger-initializer.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let script: String = response
        .text()
        .await
        .unwrap()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    assert!(script.contains(r#""validatorUrl":"none""#), "{script}");
    assert!(
        script.contains(r#""url":"/api/v1/openapi.json""#),
        "{script}"
    );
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
    let health = &spec["components"]["schemas"]["HealthResponse"];
    assert_eq!(health["properties"]["capabilities"]["type"], "array");
    let description = health["properties"]["capabilities"]["description"]
        .as_str()
        .unwrap();
    assert!(description.ends_with("Always sent."), "{description}");
    assert!(
        health["required"]
            .as_array()
            .unwrap()
            .contains(&json!("capabilities"))
    );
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
