mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use common::binary::{Server, command};
use common::{engines, spawn_app};
use gridflow_store::Store;
use gridflow_store_sqlite::SqliteStore;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE};
use serde_json::{Value, json};
use tempfile::TempDir;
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

#[tokio::test]
async fn docs_are_gzipped_and_reports_are_not() {
    let app = spawn_app().await;
    let token = app.owner_token().await;
    let get = |path: &str| {
        app.client
            .get(app.url(path))
            .bearer_auth(&token)
            .header(ACCEPT_ENCODING, "gzip")
            .send()
    };
    for path in [
        "/docs/",
        "/docs/swagger-ui.css",
        "/docs/swagger-ui-bundle.js",
    ] {
        let zipped = get(path).await.unwrap();
        assert_eq!(zipped.status(), 200, "{path}");
        assert_eq!(zipped.headers()[CONTENT_ENCODING], "gzip", "{path}");
        let zipped = zipped.bytes().await.unwrap();
        assert!(zipped.starts_with(&[0x1f, 0x8b]), "{path}");
        let plain = app.client.get(app.url(path)).send().await.unwrap();
        assert!(!plain.headers().contains_key(CONTENT_ENCODING), "{path}");
        assert!(zipped.len() < plain.bytes().await.unwrap().len(), "{path}");
    }
    for (path, status, media_type) in [
        ("/api/v1/openapi.json", 200, "application/json"),
        ("/api/v1/health", 200, "application/json"),
        (
            "/api/v1/reports/income-statement?period=year&year=2027",
            200,
            "application/json",
        ),
        (
            "/api/v1/reports/income-statement/pdf?period=year&year=2027",
            200,
            "application/pdf",
        ),
        (
            "/api/v1/reports/income-statement/sankey.svg?period=year&year=2027",
            200,
            "image/svg+xml",
        ),
        ("/api/v1/backup", 200, "application/octet-stream"),
        ("/api/v1/backup?lang=fr", 422, "application/json"),
        ("/api/v1/does-not-exist", 404, "application/json"),
    ] {
        let response = get(path).await.unwrap();
        assert_eq!(response.status(), status, "{path}");
        let headers = response.headers();
        let found = headers[CONTENT_TYPE].to_str().unwrap();
        assert!(found.starts_with(media_type), "{path}: {found}");
        assert!(!headers.contains_key(CONTENT_ENCODING), "{path}");
    }
}

fn healthcheck(bind: &str) -> (Option<i32>, String, Duration) {
    let dir = TempDir::new().unwrap();
    let started = Instant::now();
    let output = command(
        dir.path(),
        &[
            ("GRIDFLOW_BIND", bind),
            ("HTTP_PROXY", "http://127.0.0.1:1"),
            ("ALL_PROXY", "http://127.0.0.1:1"),
        ],
    )
    .arg("healthcheck")
    .output()
    .unwrap();
    let shown = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.code(), shown, started.elapsed())
}

#[test]
fn healthcheck_finds_the_server_wherever_it_listens() {
    let dir = TempDir::new().unwrap();
    let server = Server::start(dir.path(), &[]);
    let port = server.address.rsplit(':').next().unwrap();
    for host in ["127.0.0.1", "0.0.0.0", "[::]", "[::ffff:127.0.0.1]"] {
        let (code, shown, _) = healthcheck(&format!("{host}:{port}"));
        assert_eq!(code, Some(0), "{host}: {shown}");
    }
}

#[test]
fn healthcheck_reports_a_dead_server() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let (code, _, elapsed) = healthcheck(&silent.local_addr().unwrap().to_string());
    assert_eq!(code, Some(1));
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");

    let failing = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = failing.local_addr().unwrap().to_string();
    let answer = std::thread::spawn(move || {
        let (mut stream, _) = failing.accept().unwrap();
        let mut request = [0; 1024];
        assert_ne!(stream.read(&mut request).unwrap(), 0);
        stream
            .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let (code, shown, _) = healthcheck(&address);
    answer.join().unwrap();
    assert_eq!(code, Some(1));
    assert!(shown.contains("500"), "{shown}");

    for dead in [address.as_str(), "127.0.0.1:0", "nowhere"] {
        let (code, shown, _) = healthcheck(dead);
        assert_eq!(code, Some(1), "{dead}");
        assert!(shown.contains(dead), "{shown}");
    }
}

fn setup_body() -> String {
    json!({
        "business_name": "Acme Supplies",
        "base_currency": "MXN",
        "username": "daniel",
        "display_name": "Daniel Suarez",
        "password": "correct horse battery",
        "setup_code": "7KQ0-M1XW-93TB",
    })
    .to_string()
}

fn half_sent_setup(address: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "POST /api/v1/setup HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        setup_body().len()
    )
    .unwrap();
    let mut answer = [0; 25];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_request_does_not_hold_the_stop() {
    let dir = TempDir::new().unwrap();
    let store = gridflow_api::open_sqlite_file(&dir.path().join("test.db"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let grace = Duration::from_millis(300);
    let served = tokio::spawn(gridflow_api::serve_with_grace(
        listener,
        common::state(store.clone(), common::ServerOptions::default()),
        async {
            let _ = stopped.await;
        },
        grace,
    ));
    let _stuck = tokio::task::spawn_blocking(move || half_sent_setup(&address))
        .await
        .unwrap();
    let asked = Instant::now();
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(asked.elapsed() >= grace, "{:?}", asked.elapsed());
    store.close().await;
}

#[cfg(unix)]
#[test]
fn sigterm_lets_a_request_finish() {
    let dir = TempDir::new().unwrap();
    let mut server = Server::start(dir.path(), &[("GRIDFLOW_SETUP_CODE", "7KQ0-M1XW-93TB")]);
    let mut idle = TcpStream::connect(&server.address).unwrap();
    write!(idle, "GET /api/v1/health HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    assert_ne!(idle.read(&mut [0; 1024]).unwrap(), 0);
    let mut request = half_sent_setup(&server.address);

    let killed = std::process::Command::new("sh")
        .args(["-c", &format!("kill -TERM {}", server.child.id())])
        .status()
        .unwrap();
    assert!(killed.success());
    server.read_until("shutting down");
    let asked = Instant::now();
    request.write_all(setup_body().as_bytes()).unwrap();
    let mut answer = String::new();
    request.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 201 "), "{answer}");

    assert_eq!(server.child.wait().unwrap().code(), Some(0));
    assert!(
        asked.elapsed() < Duration::from_secs(5),
        "{:?}",
        asked.elapsed()
    );
    assert!(dir.path().join("gridflow.db").exists());
    assert!(!dir.path().join("gridflow.db-wal").exists());
}
