mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::routing::get;
use chrono::NaiveDate;
use common::{TestApp, assert_error, engines, engines_with_fx, get as api_get};
use gridflow_api::fx::{BanxicoFix, FxError, FxSource};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const TOKEN: &str = "test-token-9f3a";
const SUGGESTED: &str = "/exchange-rates/suggested";
const UPSTREAM_DETAIL: &str = "upstream-internal-detail";

#[derive(Debug, Clone, PartialEq)]
struct Seen {
    path: String,
    token: Option<String>,
    accept: Option<String>,
}

#[derive(Clone)]
struct Mock {
    reply: Arc<Mutex<(StatusCode, String, Option<String>)>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Mock {
    fn respond(&self, status: u16, body: impl Into<String>) {
        *self.reply.lock().unwrap() = (StatusCode::from_u16(status).unwrap(), body.into(), None);
    }

    fn redirect_to(&self, location: impl Into<String>) {
        *self.reply.lock().unwrap() = (StatusCode::FOUND, String::new(), Some(location.into()));
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

async fn series(
    State(mock): State<Mock>,
    uri: Uri,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, String) {
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let token = text("bmx-token");
    mock.seen.lock().unwrap().push(Seen {
        path: uri.path().to_owned(),
        token: token.clone(),
        accept: text("accept"),
    });
    let mut reply_headers = HeaderMap::new();
    reply_headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    if token.as_deref() != Some(TOKEN) {
        return (StatusCode::UNAUTHORIZED, reply_headers, "{}".to_owned());
    }
    let (status, body, location) = mock.reply.lock().unwrap().clone();
    if let Some(location) = location {
        reply_headers.insert(header::LOCATION, location.parse().unwrap());
    }
    (status, reply_headers, body)
}

async fn spawn_mock(status: u16, body: impl Into<String>) -> (String, Mock) {
    let mock = Mock {
        reply: Arc::new(Mutex::new((StatusCode::OK, String::new(), None))),
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    mock.respond(status, body);
    let router = Router::new()
        .route("/v1/series/SF43718/datos/{from}/{to}", get(series))
        .with_state(mock.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{address}/v1"), mock)
}

fn banxico(datos: &[(&str, &str)]) -> String {
    let datos: Vec<Value> = datos
        .iter()
        .map(|(fecha, dato)| json!({ "fecha": fecha, "dato": dato }))
        .collect();
    json!({ "bmx": { "series": [{ "idSerie": "SF43718", "titulo": "FIX", "datos": datos }] } })
        .to_string()
}

fn january_fix() -> String {
    banxico(&[
        ("13/01/2027", "17.1000"),
        ("14/01/2027", "17.1234"),
        ("15/01/2027", "N/E"),
        ("18/01/2027", "99.0000"),
    ])
}

fn source(url: String) -> Arc<dyn FxSource> {
    Arc::new(BanxicoFix::new(url, TOKEN).unwrap())
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

async fn suggested(app: &TestApp, token: &str, query: &str) -> (u16, Value) {
    api_get(app, &format!("{SUGGESTED}?{query}"), token).await
}

const SATURDAY: &str = "currency=USD&date=2027-01-16";

#[tokio::test]
async fn parses_the_latest_published_fix() {
    let (url, mock) = spawn_mock(200, january_fix()).await;
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        let (status, body) = suggested(&app, &token, SATURDAY).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        assert_eq!(
            body,
            json!({
                "currency": "USD",
                "date": "2027-01-14",
                "rate": "17.123400",
                "source": "banxico_fix",
            }),
            "{}",
            app.engine
        );
        let (_, body) = suggested(&app, &token, "currency=usd&date=2027-01-13").await;
        assert_eq!(
            (&body["date"], &body["rate"]),
            (&json!("2027-01-13"), &json!("17.100000"))
        );
    }
    let paths: Vec<String> = mock.seen().into_iter().map(|seen| seen.path).collect();
    assert!(paths.contains(&"/v1/series/SF43718/datos/2027-01-06/2027-01-16".to_owned()));
    assert!(paths.contains(&"/v1/series/SF43718/datos/2027-01-03/2027-01-13".to_owned()));
}

#[tokio::test]
async fn the_source_returns_the_exact_micro_rate() {
    let (url, _) = spawn_mock(200, january_fix()).await;
    let (date, rate) = source(url)
        .usd_fix(day(2027, 1, 16))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(date, day(2027, 1, 14));
    assert_eq!(rate.micro, 17_123_400);
}

#[tokio::test]
async fn sends_the_token_header() {
    let (url, mock) = spawn_mock(200, january_fix()).await;
    source(url.clone()).usd_fix(day(2027, 1, 16)).await.unwrap();
    assert_eq!(
        mock.seen(),
        [Seen {
            path: "/v1/series/SF43718/datos/2027-01-06/2027-01-16".to_owned(),
            token: Some(TOKEN.to_owned()),
            accept: Some("application/json".to_owned()),
        }]
    );
    let wrong = BanxicoFix::new(url, "another-token").unwrap();
    let error = wrong.usd_fix(day(2027, 1, 16)).await.unwrap_err();
    assert!(matches!(error, FxError::Status(401)), "{error:?}");
}

#[tokio::test]
async fn disabled_source_is_409() {
    for app in engines().await {
        let token = app.owner_token().await;
        let response = suggested(&app, &token, SATURDAY).await;
        assert_error(&app, response, 409, "fx_source_disabled");
    }
}

#[tokio::test]
async fn upstream_500_is_502() {
    let (url, mock) = spawn_mock(500, UPSTREAM_DETAIL).await;
    let (other_url, other) = spawn_mock(200, january_fix()).await;
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        let response = suggested(&app, &token, SATURDAY).await;
        let text = response.1.to_string();
        assert_error(&app, response, 502, "fx_source_error");
        assert!(
            !text.contains(UPSTREAM_DETAIL) && !text.contains(TOKEN),
            "{text}"
        );
        mock.redirect_to(format!(
            "{other_url}/series/SF43718/datos/2027-01-06/2027-01-16"
        ));
        let response = suggested(&app, &token, SATURDAY).await;
        assert_error(&app, response, 502, "fx_source_error");
        mock.respond(500, UPSTREAM_DETAIL);
    }
    assert!(other.seen().is_empty());
}

#[tokio::test]
async fn unreadable_answers_are_502() {
    let (url, mock) = spawn_mock(200, "").await;
    let answers = [
        "not json",
        "",
        "{}",
        r#"{"bmx":{"series":[]}}"#,
        r#"{"bmx":{"series":[{"datos":[{"fecha":"2027-01-14","dato":"17.1234"}]}]}}"#,
        r#"{"bmx":{"series":[{"datos":[{"fecha":"14/01/2027"}]}]}}"#,
    ];
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        for answer in answers {
            mock.respond(200, answer);
            let response = suggested(&app, &token, SATURDAY).await;
            assert_eq!(response.0, 502, "{answer}: {}", response.1);
            assert_eq!(response.1["code"], "fx_source_error", "{answer}");
        }
    }
}

#[tokio::test]
async fn an_unreachable_source_is_502() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", closed.local_addr().unwrap());
    drop(closed);
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        let response = suggested(&app, &token, SATURDAY).await;
        assert_error(&app, response, 502, "fx_source_error");
    }
}

#[tokio::test]
async fn nothing_published_in_the_window_is_404() {
    let (url, mock) = spawn_mock(200, "").await;
    let answers = [
        banxico(&[("18/01/2027", "17.0000")]),
        banxico(&[("14/01/2027", "N/E"), ("15/01/2027", "N/E")]),
        banxico(&[]),
        r#"{"bmx":{"series":[{"idSerie":"SF43718"}]}}"#.to_owned(),
    ];
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        for answer in &answers {
            mock.respond(200, answer.as_str());
            let response = suggested(&app, &token, SATURDAY).await;
            assert_eq!(response.0, 404, "{answer}: {}", response.1);
            assert_eq!(response.1["code"], "not_found", "{answer}");
        }
    }
}

#[tokio::test]
async fn non_usd_is_422() {
    let (url, mock) = spawn_mock(200, january_fix()).await;
    let bad = [
        "currency=EUR&date=2027-01-16",
        "currency=XXX&date=2027-01-16",
        "currency=MXN&date=2027-01-16",
        "date=2027-01-16",
        "currency=USD",
        "currency=USD&date=2027-13-01",
        "currency=USD&date=yesterday",
        "currency=USD&date=2027-01-16&extra=1",
    ];
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token().await;
        for query in bad {
            let response = suggested(&app, &token, query).await;
            assert_error(&app, response, 422, "validation_error");
        }
    }
    assert!(mock.seen().is_empty());
}

#[tokio::test]
async fn a_base_currency_other_than_mxn_is_422() {
    let (url, mock) = spawn_mock(200, january_fix()).await;
    for app in engines_with_fx(source(url)).await {
        let token = app.owner_token_with_base("USD").await;
        let response = suggested(&app, &token, SATURDAY).await;
        assert_error(&app, response, 422, "validation_error");
    }
    assert!(mock.seen().is_empty());
}

#[tokio::test]
async fn any_signed_in_role_can_ask_and_anonymous_cannot() {
    let (url, _) = spawn_mock(200, january_fix()).await;
    for app in engines_with_fx(source(url)).await {
        let viewer = app.viewer_token().await;
        let (status, body) = suggested(&app, &viewer, SATURDAY).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        let response = suggested(&app, "not-a-token", SATURDAY).await;
        assert_error(&app, response, 401, "unauthenticated");
    }
}

#[test]
fn banxico_fix_debug_redacts_the_token() {
    let source = BanxicoFix::new("https://user:hunter2@example.test/v1", TOKEN).unwrap();
    let debug = format!("{source:?} {source:#?}");
    assert!(!debug.contains(TOKEN), "{debug}");
    assert!(!debug.contains("hunter2"), "{debug}");
    assert!(
        debug.contains("https://user:***@example.test/v1"),
        "{debug}"
    );
}

#[test]
fn a_token_that_is_not_a_header_value_is_rejected_without_echoing_it() {
    let error = BanxicoFix::new("https://example.test/v1", "bad\ntoken").unwrap_err();
    assert!(matches!(error, FxError::Config(_)), "{error:?}");
    assert!(!error.to_string().contains("bad"), "{error}");
}
