mod common;

use std::time::Duration;

use common::{spawn_app, spawn_app_with_limiter};
use gridflow_api::RenderLimiter;
use reqwest::header::HeaderMap;
use serde_json::Value;

const MARCH: &str = "period=month&year=2027&month=3";
const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#1565C0"/></svg>"##;

async fn fetch(app: &common::TestApp, token: &str, path: &str) -> (u16, HeaderMap, Vec<u8>) {
    let response = app
        .client
        .get(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.bytes().await.unwrap().to_vec())
}

#[tokio::test]
async fn json_reports_are_no_store() {
    let app = spawn_app().await;
    let token = app.owner_token().await;
    let reports = [
        "income-statement",
        "expenses",
        "sales",
        "vat",
        "inventory",
        "receivables",
        "payables",
        "money-accounts",
        "fixed-assets",
    ];
    for report in reports {
        let (status, headers, _) = fetch(&app, &token, &format!("/reports/{report}?{MARCH}")).await;
        assert_eq!(status, 200, "{report}");
        assert_eq!(headers["cache-control"], "no-store", "{report}");
    }
}

#[tokio::test]
async fn logo_is_no_store() {
    let app = spawn_app().await;
    let token = app.owner_token().await;
    let response = app
        .client
        .put(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(&token)
        .header("content-type", "image/svg+xml")
        .body(LOGO)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    let (status, headers, _) = fetch(&app, &token, "/business-profile/logo").await;
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
}

#[tokio::test]
async fn png_and_pdf_answer_503_when_busy() {
    let limiter = RenderLimiter::new(1, Duration::ZERO);
    let app = spawn_app_with_limiter(limiter.clone()).await;
    let token = app.owner_token().await;
    let held = limiter.try_hold().unwrap();
    for path in [
        format!("/reports/income-statement/sankey.png?{MARCH}"),
        format!("/reports/package/pdf?{MARCH}"),
    ] {
        let (status, headers, body) = fetch(&app, &token, &path).await;
        assert_eq!(status, 503, "{path}");
        assert_eq!(headers["retry-after"], "5", "{path}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "server_busy", "{path}");
    }
    let (status, _, _) = fetch(
        &app,
        &token,
        &format!("/reports/income-statement/sankey.svg?{MARCH}"),
    )
    .await;
    assert_eq!(status, 200);
    drop(held);
    let (status, _, _) = fetch(
        &app,
        &token,
        &format!("/reports/income-statement/sankey.png?{MARCH}"),
    )
    .await;
    assert_eq!(status, 200);
}
