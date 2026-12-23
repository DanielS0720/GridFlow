mod common;

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use common::{ServerOptions, TestApp, spawn_app, spawn_app_with};
use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS, verify_password};
use gridflow_api::{SetupCode, SetupGate, TrustedProxies};
use gridflow_store::Role;
use reqwest::Response;
use serde_json::{Value, json};
use tempfile::TempDir;

const CODE: &str = "7KQ0-M1XW-93TB";
const WRONG_CODE: &str = "7KQ0-M1XW-93TC";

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
    for status in ["201", "403", "409", "422", "429"] {
        assert!(operation["responses"][status].is_object(), "{status}");
    }
    let password = &spec["components"]["schemas"]["SetupRequest"]["properties"]["password"];
    assert_eq!(password["minLength"], MIN_PASSWORD_CHARS);
    assert_eq!(password["maxLength"], MAX_PASSWORD_CHARS);
    assert!(!spec.to_string().contains("password_hash"));
}

async fn spawn_with_code() -> TestApp {
    spawn_app_with(ServerOptions {
        trusted_proxies: TrustedProxies::parse("127.0.0.0/8").unwrap(),
        setup: SetupGate::new(&SetupCode::parse(CODE).unwrap()),
        ..ServerOptions::default()
    })
    .await
}

async fn setup_from(app: &TestApp, forwarded: &str, code: Option<&str>) -> (u16, Value) {
    let mut body = payload();
    if let Some(code) = code {
        body["setup_code"] = json!(code);
    }
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .header("x-forwarded-for", forwarded)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

async fn asks_for_the_code(app: &TestApp) -> bool {
    let response = app
        .client
        .get(app.url("/api/v1/health"))
        .send()
        .await
        .unwrap();
    let text = response.text().await.unwrap();
    assert!(!text.contains("7KQ0"), "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    body["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("setup_code"))
}

#[tokio::test]
async fn setup_without_the_code_is_refused() {
    let app = spawn_with_code().await;
    assert!(asks_for_the_code(&app).await);
    let missing = setup_from(&app, "198.51.100.7", None).await;
    assert_eq!(missing.0, 403);
    assert_eq!(missing.1["code"], "setup_code_required");
    for code in ["", WRONG_CODE] {
        let refused = setup_from(&app, "198.51.100.7", Some(code)).await;
        assert_eq!(refused, missing, "{code:?}");
    }
    assert!(!health_initialized(&app).await);
}

#[tokio::test]
async fn setup_with_the_code_works_in_any_case_and_without_dashes() {
    let app = spawn_with_code().await;
    let created = setup_from(&app, "198.51.100.7", Some(" 7kqo mlxw93tb ")).await;
    assert_eq!(created.0, 201, "{}", created.1);
    assert!(health_initialized(&app).await);
    assert!(!asks_for_the_code(&app).await);
    let mut answers = Vec::new();
    for code in [Some(CODE), Some(WRONG_CODE), None] {
        answers.push(setup_from(&app, "198.51.100.7", code).await);
    }
    assert_eq!(answers[0].0, 409);
    assert_eq!(answers[0].1["code"], "already_initialized");
    assert_eq!(answers[1], answers[0]);
    assert_eq!(answers[2], answers[0]);
}

#[tokio::test]
async fn two_setups_with_the_code_at_once_create_one_business() {
    let app = spawn_with_code().await;
    let (a, b) = tokio::join!(
        setup_from(&app, "198.51.100.7", Some(CODE)),
        setup_from(&app, "198.51.100.8", Some(CODE))
    );
    let mut statuses = [a.0, b.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409]);
    assert_eq!(app.store().list_users().await.unwrap().len(), 1);
}

#[tokio::test]
async fn guessing_is_limited() {
    let app = spawn_with_code().await;
    for _ in 0..25 {
        assert_eq!(setup_from(&app, "198.51.100.7", None).await.0, 403);
    }
    for _ in 0..20 {
        let guess = setup_from(&app, "198.51.100.7", Some(WRONG_CODE)).await;
        assert_eq!(guess.0, 403);
    }
    let blocked = setup_from(&app, "198.51.100.7", Some(CODE)).await;
    assert_eq!(blocked.0, 429);
    assert_eq!(blocked.1["code"], "too_many_attempts");
    let other = setup_from(&app, "198.51.100.8", Some(CODE)).await;
    assert_eq!(other.0, 201, "{}", other.1);
    let after = setup_from(&app, "198.51.100.7", Some(CODE)).await;
    assert_eq!(after.0, 409);
}

fn server(workdir: &Path, code: Option<&str>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gridflow-api"));
    for (name, _) in std::env::vars() {
        if name.starts_with("GRIDFLOW_") || name == "RUST_LOG" {
            command.env_remove(name);
        }
    }
    command
        .current_dir(workdir)
        .env("GRIDFLOW_BIND", "127.0.0.1:0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(code) = code {
        command.env("GRIDFLOW_SETUP_CODE", code);
    }
    command
}

struct Server {
    child: Child,
    stdout: BufReader<std::process::ChildStdout>,
    url: String,
    log: String,
}

impl Server {
    fn start(workdir: &Path, code: Option<&str>) -> Server {
        let mut child = server(workdir, code).spawn().unwrap();
        let mut server = Server {
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            url: String::new(),
            log: String::new(),
        };
        while !server.log.contains("GridFlow API listening") {
            assert_ne!(server.stdout.read_line(&mut server.log).unwrap(), 0);
        }
        let address = server.log.rsplit("127.0.0.1:").next().unwrap();
        let port: String = address.chars().take_while(char::is_ascii_digit).collect();
        server.url = format!("http://127.0.0.1:{port}/api/v1");
        server
    }

    async fn setup(&self, code: &str) -> u16 {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        client
            .post(format!("{}/setup", self.url))
            .json(&with("setup_code", json!(code)))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    fn stop(mut self) -> String {
        self.child.kill().unwrap();
        self.stdout.read_to_string(&mut self.log).unwrap();
        let mut errors = self.child.stderr.take().unwrap();
        errors.read_to_string(&mut self.log).unwrap();
        std::mem::take(&mut self.log)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn logged_code(log: &str) -> Option<String> {
    let (_, rest) = log.split_once("setup code: ")?;
    Some(rest.chars().take(14).collect())
}

#[tokio::test]
async fn a_new_server_logs_its_code_once_until_there_is_a_business() {
    let dir = TempDir::new().unwrap();
    let mut first = Server::start(dir.path(), None);
    first.stdout.read_line(&mut first.log).unwrap();
    let old = logged_code(&first.log).unwrap();
    drop(first);

    let mut second = Server::start(dir.path(), None);
    second.stdout.read_line(&mut second.log).unwrap();
    let code = logged_code(&second.log).unwrap();
    assert_ne!(code, old);
    assert_eq!(second.setup(&old).await, 403);
    assert_eq!(second.setup(&code).await, 201);
    let log = second.stop();
    assert_eq!(log.matches(&code).count(), 1, "{log}");

    let third = Server::start(dir.path(), Some(CODE));
    assert_eq!(third.setup(CODE).await, 409);
    let log = third.stop();
    assert!(logged_code(&log).is_none(), "{log}");
    assert!(!log.contains(CODE), "{log}");
}

#[tokio::test]
async fn the_code_can_be_chosen_and_a_weak_one_stops_the_start() {
    let dir = TempDir::new().unwrap();
    let mut chosen = Server::start(dir.path(), Some("7kq0m1xw93tb"));
    chosen.stdout.read_line(&mut chosen.log).unwrap();
    assert_eq!(logged_code(&chosen.log).as_deref(), Some(CODE));
    drop(chosen);

    let refused = server(dir.path(), Some("hunter2hunter2")).output().unwrap();
    assert_eq!(refused.status.code(), Some(1));
    let shown = String::from_utf8_lossy(&refused.stderr);
    assert!(shown.contains("GRIDFLOW_SETUP_CODE"), "{shown}");
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(refused.stdout.is_empty());
}
