mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{TestApp, engines};
use gridflow_api::auth::password::verify_password;
use reqwest::Response;
use serde_json::{Value, json};
use tempfile::TempDir;

const OWNER_PASSWORD: &str = "correct horse battery";
const STAFF_PASSWORD: &str = "another good password";
const NEW_PASSWORD: &str = "a brand new password";
const SUCCESS: &str = "password reset for daniel; all their sessions were closed";

async fn login_status(app: &TestApp, username: &str, password: &str) -> u16 {
    app.client
        .post(app.url("/api/v1/auth/login"))
        .json(&json!({ "username": username, "password": password }))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn me_status(app: &TestApp, token: &str) -> u16 {
    app.client
        .get(app.url("/api/v1/auth/me"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn user_id(app: &TestApp, token: &str) -> String {
    let body: Value = app
        .client
        .get(app.url("/api/v1/auth/me"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["user"]["id"].as_str().unwrap().to_owned()
}

async fn create_user(app: &TestApp, token: &str, username: &str, role: &str) -> String {
    let response = app
        .client
        .post(app.url("/api/v1/users"))
        .bearer_auth(token)
        .json(&json!({
            "username": username,
            "display_name": "Maria Lopez",
            "password": STAFF_PASSWORD,
            "role": role,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "{}", app.engine);
    let body: Value = response.json().await.unwrap();
    body["user"]["id"].as_str().unwrap().to_owned()
}

async fn set_active(app: &TestApp, token: &str, id: &str, active: bool) {
    let response = app
        .client
        .patch(app.url(&format!("/api/v1/users/{id}")))
        .bearer_auth(token)
        .json(&json!({ "active": active }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", app.engine);
}

async fn put_password(app: &TestApp, token: &str, id: &str, body: &Value) -> Response {
    app.client
        .put(app.url(&format!("/api/v1/users/{id}/password")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap()
}

async fn assert_error(app: &TestApp, response: Response, status: u16, code: &str) {
    assert_eq!(response.status(), status, "{}", app.engine);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], code, "{}: {body}", app.engine);
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
}

async fn assert_unchanged(app: &TestApp, username: &str, password: &str, token: &str) {
    assert_eq!(
        login_status(app, username, password).await,
        200,
        "{}",
        app.engine
    );
    assert_eq!(me_status(app, token).await, 200, "{}", app.engine);
}

#[tokio::test]
async fn owner_resets_another_users_password() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = create_user(&app, &owner, "maria", "bookkeeper").await;
        let first = app.login("maria", STAFF_PASSWORD).await;
        let second = app.login("maria", STAFF_PASSWORD).await;
        let bystander = app.login("daniel", OWNER_PASSWORD).await;

        let response = put_password(&app, &owner, &id, &json!({ "password": NEW_PASSWORD })).await;
        assert_eq!(response.status(), 204, "{}", app.engine);
        assert!(response.text().await.unwrap().is_empty());

        assert_eq!(me_status(&app, &first).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &second).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &owner).await, 200, "{}", app.engine);
        assert_eq!(me_status(&app, &bystander).await, 200, "{}", app.engine);
        assert_eq!(login_status(&app, "maria", STAFF_PASSWORD).await, 401);
        assert_eq!(login_status(&app, "maria", NEW_PASSWORD).await, 200);

        let (user, hash) = app
            .store()
            .credentials_by_username("maria")
            .await
            .unwrap()
            .unwrap();
        assert!(hash.starts_with("$argon2id$"), "{}", app.engine);
        assert!(verify_password(NEW_PASSWORD, &hash));
        assert_eq!(user.role.as_str(), "bookkeeper");
        assert!(user.active);
    }
}

#[tokio::test]
async fn an_owner_can_reset_another_owner() {
    for app in engines().await {
        let first = app.owner_token().await;
        let second_id = create_user(&app, &first, "ana", "owner").await;
        let second = app.login("ana", STAFF_PASSWORD).await;
        let first_id = user_id(&app, &first).await;

        let response = put_password(
            &app,
            &second,
            &first_id,
            &json!({ "password": NEW_PASSWORD }),
        )
        .await;
        assert_eq!(response.status(), 204, "{}", app.engine);
        assert_eq!(me_status(&app, &first).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &second).await, 200, "{}", app.engine);
        assert_eq!(login_status(&app, "daniel", OWNER_PASSWORD).await, 401);
        assert_eq!(login_status(&app, "daniel", NEW_PASSWORD).await, 200);
        assert_ne!(first_id, second_id);
    }
}

#[tokio::test]
async fn resetting_your_own_password_ends_your_own_sessions() {
    for app in engines().await {
        let token = app.owner_token().await;
        let other_session = app.login("daniel", OWNER_PASSWORD).await;
        let id = user_id(&app, &token).await;

        let response = put_password(&app, &token, &id, &json!({ "password": NEW_PASSWORD })).await;
        assert_eq!(response.status(), 204, "{}", app.engine);
        assert_eq!(me_status(&app, &token).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &other_session).await, 401, "{}", app.engine);
        assert_eq!(login_status(&app, "daniel", OWNER_PASSWORD).await, 401);
        let fresh = app.login("daniel", NEW_PASSWORD).await;
        assert_eq!(me_status(&app, &fresh).await, 200, "{}", app.engine);
    }
}

#[tokio::test]
async fn resetting_a_password_does_not_activate_an_inactive_user() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = create_user(&app, &owner, "maria", "viewer").await;
        set_active(&app, &owner, &id, false).await;

        let response = put_password(&app, &owner, &id, &json!({ "password": NEW_PASSWORD })).await;
        assert_eq!(response.status(), 204, "{}", app.engine);

        let (user, hash) = app
            .store()
            .credentials_by_username("maria")
            .await
            .unwrap()
            .unwrap();
        assert!(!user.active, "{}", app.engine);
        assert!(verify_password(NEW_PASSWORD, &hash));
        assert_eq!(login_status(&app, "maria", NEW_PASSWORD).await, 401);
    }
}

#[tokio::test]
async fn bookkeeper_cannot_reset() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let owner_id = user_id(&app, &owner).await;
        let own_id = user_id(&app, &bookkeeper).await;

        for token in [&bookkeeper, &viewer] {
            for id in [owner_id.as_str(), own_id.as_str()] {
                let body = json!({ "password": NEW_PASSWORD });
                let valid = put_password(&app, token, id, &body).await;
                assert_error(&app, valid, 403, "forbidden").await;
                let body = json!({ "nonsense": true });
                let invalid = put_password(&app, token, id, &body).await;
                assert_error(&app, invalid, 403, "forbidden").await;
            }
            let malformed = put_password(&app, token, "not-a-uuid", &json!({})).await;
            assert_error(&app, malformed, 403, "forbidden").await;
        }

        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
        assert_unchanged(&app, "bookkeeper", STAFF_PASSWORD, &bookkeeper).await;
        assert_unchanged(&app, "viewer", STAFF_PASSWORD, &viewer).await;
    }
}

#[tokio::test]
async fn the_route_needs_a_session() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = user_id(&app, &owner).await;
        let url = app.url(&format!("/api/v1/users/{id}/password"));
        let body = json!({ "password": NEW_PASSWORD });

        let anonymous = app.client.put(&url).json(&body).send().await.unwrap();
        assert_error(&app, anonymous, 401, "unauthenticated").await;
        let wrong = put_password(&app, "not-a-real-token", &id, &body).await;
        assert_error(&app, wrong, 401, "unauthenticated").await;
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
    }
}

#[tokio::test]
async fn short_password_rejected() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = create_user(&app, &owner, "maria", "viewer").await;
        let maria = app.login("maria", STAFF_PASSWORD).await;

        let too_short = "x".repeat(9);
        let too_long = "x".repeat(129);
        let bodies = [
            json!({ "password": too_short }),
            json!({ "password": too_long }),
            json!({ "password": "" }),
            json!({ "password": null }),
            json!({ "password": 1_234_567_890_123_u64 }),
            json!({}),
            json!({ "password": NEW_PASSWORD, "role": "owner" }),
            json!({ "password": NEW_PASSWORD, "active": true }),
        ];
        for body in bodies {
            let response = put_password(&app, &owner, &id, &body).await;
            assert_error(&app, response, 422, "validation_error").await;
        }
        let not_json = app
            .client
            .put(app.url(&format!("/api/v1/users/{id}/password")))
            .bearer_auth(&owner)
            .header("content-type", "application/json")
            .body("{ nope")
            .send()
            .await
            .unwrap();
        assert_error(&app, not_json, 422, "validation_error").await;
        let no_body = app
            .client
            .put(app.url(&format!("/api/v1/users/{id}/password")))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_error(&app, no_body, 422, "validation_error").await;
        let body = json!({ "password": NEW_PASSWORD });
        let malformed = put_password(&app, &owner, "not-a-uuid", &body).await;
        assert_error(&app, malformed, 422, "validation_error").await;

        assert_unchanged(&app, "maria", STAFF_PASSWORD, &maria).await;
    }
}

#[tokio::test]
async fn the_length_limits_are_inclusive_and_count_characters() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = create_user(&app, &owner, "maria", "viewer").await;

        for password in [
            "x".repeat(10),
            "ñ".repeat(10),
            "y".repeat(128),
            "ñ".repeat(128),
        ] {
            let response = put_password(&app, &owner, &id, &json!({ "password": password })).await;
            assert_eq!(response.status(), 204, "{} {password}", app.engine);
            assert_eq!(login_status(&app, "maria", &password).await, 200);
        }
    }
}

#[tokio::test]
async fn resetting_an_unknown_user_is_not_found() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let unknown = "018f0000-0000-7000-8000-000000000000";
        let response =
            put_password(&app, &owner, unknown, &json!({ "password": NEW_PASSWORD })).await;
        assert_error(&app, response, 404, "not_found").await;
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
    }
}

#[tokio::test]
async fn the_route_is_not_available_before_setup() {
    for app in engines().await {
        let response = put_password(
            &app,
            "token",
            "00000000-0000-0000-0000-000000000000",
            &json!({ "password": NEW_PASSWORD }),
        )
        .await;
        assert_error(&app, response, 409, "not_initialized").await;
    }
}

#[tokio::test]
async fn only_put_is_allowed_on_the_password_route() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = user_id(&app, &owner).await;
        let url = app.url(&format!("/api/v1/users/{id}/password"));
        for request in [
            app.client.get(&url),
            app.client.post(&url),
            app.client.patch(&url),
            app.client.delete(&url),
        ] {
            let response = request
                .bearer_auth(&owner)
                .json(&json!({ "password": NEW_PASSWORD }))
                .send()
                .await
                .unwrap();
            assert_error(&app, response, 405, "method_not_allowed").await;
        }
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_password_route() {
    let app = common::spawn_app().await;
    let spec: Value = app
        .client
        .get(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let operation = &spec["paths"]["/api/v1/users/{id}/password"]["put"];
    assert!(operation.is_object());
    assert!(operation["security"][0]["bearer"].is_array());
    assert!(operation["requestBody"].is_object());
    for status in ["204", "401", "403", "404", "409", "422", "500"] {
        assert!(operation["responses"][status].is_object(), "{status}");
    }
    let schema = &spec["components"]["schemas"]["SetPasswordRequest"];
    assert!(schema.is_object());
    assert_eq!(schema["properties"]["password"]["writeOnly"], true);
    assert_eq!(schema["properties"]["password"]["minLength"], 10);
    assert_eq!(schema["properties"]["password"]["maxLength"], 128);
    assert!(!spec.to_string().contains("password_hash"));
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run_cli(database_url: &str, args: &[&str], stdin: Option<&str>) -> Run {
    let workdir = TempDir::new().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_gridflow-api"));
    command.args(args).current_dir(workdir.path());
    for (name, _) in std::env::vars() {
        if name.starts_with("GRIDFLOW_") || name == "RUST_LOG" {
            command.env_remove(name);
        }
    }
    command.env("GRIDFLOW_DATABASE_URL", database_url);
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(input) = stdin {
        let mut pipe = child.stdin.take().unwrap();
        let _ = pipe.write_all(input.as_bytes());
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        !workdir.path().join("gridflow.db").exists(),
        "the command used the default database"
    );
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn assert_never_printed(run: &Run, secret: &str) {
    assert!(!run.stdout.contains(secret), "stdout: {}", run.stdout);
    assert!(!run.stderr.contains(secret), "stderr: {}", run.stderr);
}

#[tokio::test]
async fn reset_owner_sets_the_password_and_closes_every_session() {
    for app in engines().await {
        let first = app.owner_token().await;
        let second = app.login("daniel", OWNER_PASSWORD).await;
        let bookkeeper = app.bookkeeper_token().await;

        let run = run_cli(
            &app.database_url,
            &["reset-owner", "daniel"],
            Some(&format!("{NEW_PASSWORD}\n")),
        );
        assert_eq!(run.code, Some(0), "{}: {}", app.engine, run.stderr);
        assert_eq!(run.stdout.trim_end(), SUCCESS, "{}", app.engine);
        assert_never_printed(&run, NEW_PASSWORD);

        assert_eq!(me_status(&app, &first).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &second).await, 401, "{}", app.engine);
        assert_eq!(me_status(&app, &bookkeeper).await, 200, "{}", app.engine);
        assert_eq!(login_status(&app, "daniel", OWNER_PASSWORD).await, 401);
        let fresh = app.login("daniel", NEW_PASSWORD).await;
        assert_eq!(me_status(&app, &fresh).await, 200, "{}", app.engine);
    }
}

#[tokio::test]
async fn reset_owner_normalizes_the_username_and_trims_only_the_line_ending() {
    for app in engines().await {
        let token = app.owner_token().await;
        let password = "  spaces around me  ";

        let run = run_cli(
            &app.database_url,
            &["reset-owner", " DANIEL "],
            Some(&format!("{password}\r\n")),
        );
        assert_eq!(run.code, Some(0), "{}: {}", app.engine, run.stderr);
        assert_eq!(run.stdout.trim_end(), SUCCESS, "{}", app.engine);
        assert_eq!(me_status(&app, &token).await, 401, "{}", app.engine);
        assert_eq!(login_status(&app, "daniel", "spaces around me").await, 401);
        assert_eq!(login_status(&app, "daniel", password).await, 200);
    }
}

#[tokio::test]
async fn reset_owner_reads_a_last_line_without_a_line_ending() {
    for app in engines().await {
        app.owner_token().await;
        let run = run_cli(
            &app.database_url,
            &["reset-owner", "daniel"],
            Some(NEW_PASSWORD),
        );
        assert_eq!(run.code, Some(0), "{}: {}", app.engine, run.stderr);
        assert_eq!(login_status(&app, "daniel", NEW_PASSWORD).await, 200);
    }
}

#[tokio::test]
async fn reset_owner_reads_only_the_first_line() {
    for app in engines().await {
        app.owner_token().await;
        let run = run_cli(
            &app.database_url,
            &["reset-owner", "daniel"],
            Some(&format!("{NEW_PASSWORD}\nsomething else entirely\n")),
        );
        assert_eq!(run.code, Some(0), "{}: {}", app.engine, run.stderr);
        assert_eq!(login_status(&app, "daniel", NEW_PASSWORD).await, 200);
    }
}

#[tokio::test]
async fn reset_owner_refuses_users_who_are_not_owners() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;

        for username in ["bookkeeper", "nobody-by-that-name"] {
            let run = run_cli(
                &app.database_url,
                &["reset-owner", username],
                Some(&format!("{NEW_PASSWORD}\n")),
            );
            assert_eq!(run.code, Some(1), "{} {username}", app.engine);
            assert!(run.stdout.is_empty(), "{}", run.stdout);
            assert!(
                run.stderr
                    .contains("the user must exist and have the owner role"),
                "{}",
                run.stderr
            );
            assert_never_printed(&run, NEW_PASSWORD);
        }
        assert_unchanged(&app, "bookkeeper", STAFF_PASSWORD, &bookkeeper).await;
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
        assert_eq!(login_status(&app, "bookkeeper", NEW_PASSWORD).await, 401);
    }
}

#[tokio::test]
async fn reset_owner_rejects_a_password_the_api_would_reject() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let long_line = format!("{}\n", "z".repeat(129));
        let inputs = ["tooshort1\n", "\n", "", "\r\n", long_line.as_str()];
        for input in inputs {
            let run = run_cli(&app.database_url, &["reset-owner", "daniel"], Some(input));
            assert_eq!(run.code, Some(1), "{} {input:?}", app.engine);
            assert!(run.stdout.is_empty(), "{}", run.stdout);
            assert!(!run.stderr.is_empty(), "{input:?}");
            assert_never_printed(&run, "tooshort1");
            assert_never_printed(&run, &"z".repeat(129));
        }
        let run = run_cli(
            &app.database_url,
            &["reset-owner", "daniel"],
            Some("tooshort1\n"),
        );
        assert!(run.stderr.contains("between 10 and 128"), "{}", run.stderr);
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
    }
}

#[tokio::test]
async fn reset_owner_reactivates_an_inactive_owner() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let id = create_user(&app, &owner, "ana", "owner").await;
        let old = app.login("ana", STAFF_PASSWORD).await;
        set_active(&app, &owner, &id, false).await;
        assert_eq!(login_status(&app, "ana", STAFF_PASSWORD).await, 401);

        let run = run_cli(
            &app.database_url,
            &["reset-owner", "ana"],
            Some(&format!("{NEW_PASSWORD}\n")),
        );
        assert_eq!(run.code, Some(0), "{}: {}", app.engine, run.stderr);
        assert!(
            run.stdout
                .starts_with("password reset for ana; all their sessions were closed"),
            "{}",
            run.stdout
        );
        assert_eq!(me_status(&app, &old).await, 401, "{}", app.engine);
        let fresh = app.login("ana", NEW_PASSWORD).await;
        assert_eq!(me_status(&app, &fresh).await, 200, "{}", app.engine);
        assert_unchanged(&app, "daniel", OWNER_PASSWORD, &owner).await;
    }
}

#[tokio::test]
async fn reset_owner_on_a_business_that_is_not_set_up_fails_clearly() {
    for app in engines().await {
        let run = run_cli(
            &app.database_url,
            &["reset-owner", "daniel"],
            Some(&format!("{NEW_PASSWORD}\n")),
        );
        assert_eq!(run.code, Some(1), "{}", app.engine);
        assert!(run.stdout.is_empty(), "{}", run.stdout);
        assert!(run.stderr.contains("not set up"), "{}", run.stderr);
        assert!(
            run.stderr.contains("check GRIDFLOW_DATABASE_URL"),
            "{}",
            run.stderr
        );
        let shown = if app.engine == "sqlite" {
            app.database_url.clone()
        } else {
            let mut url = url::Url::parse(&app.database_url).unwrap();
            url.set_password(Some("***")).unwrap();
            url.to_string()
        };
        assert!(run.stderr.contains(&shown), "{shown}: {}", run.stderr);
    }
}

#[test]
fn reset_owner_never_creates_a_missing_sqlite_database() {
    let dir = TempDir::new().unwrap();
    let (url, path) = unused_sqlite_url(dir.path());
    let run = run_cli(
        &url,
        &["reset-owner", "daniel"],
        Some(&format!("{NEW_PASSWORD}\n")),
    );
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(
        run.stderr.contains(&format!(
            "database not found at {url}; check GRIDFLOW_DATABASE_URL"
        )),
        "{}",
        run.stderr
    );
    assert_never_printed(&run, NEW_PASSWORD);
    assert!(!path.exists(), "reset-owner created the database");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn unused_sqlite_url(dir: &Path) -> (String, std::path::PathBuf) {
    let path = dir.join("never-created.db");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    (url, path)
}

#[test]
fn bad_arguments_print_usage_and_exit_2_without_touching_the_database() {
    let dir = TempDir::new().unwrap();
    let (url, path) = unused_sqlite_url(dir.path());
    let cases: [&[&str]; 8] = [
        &["reset-owner"],
        &["reset-owner", "daniel", "extra"],
        &["reset-owner", "daniel", "--password", "hunter2hunter2"],
        &["reset-owner", "--password", "hunter2hunter2"],
        &["--password=hunter2hunter2"],
        &["frobnicate"],
        &["frobnicate", "daniel"],
        &[""],
    ];
    for args in cases {
        let run = run_cli(&url, args, None);
        assert_eq!(run.code, Some(2), "{args:?}: {}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
        assert!(run.stderr.contains("Usage"), "{args:?}: {}", run.stderr);
        assert!(run.stderr.contains("reset-owner"), "{args:?}");
        assert_never_printed(&run, "hunter2hunter2");
        assert!(!path.exists(), "{args:?} created the database");
    }
}

#[test]
fn help_prints_usage_and_exits_0() {
    let dir = TempDir::new().unwrap();
    let (url, path) = unused_sqlite_url(dir.path());
    for args in [
        &["--help"][..],
        &["-h"],
        &["help"],
        &["reset-owner", "--help"],
    ] {
        let run = run_cli(&url, args, None);
        assert_eq!(run.code, Some(0), "{args:?}: {}", run.stderr);
        assert!(run.stdout.contains("Usage"), "{args:?}: {}", run.stdout);
        assert!(run.stdout.contains("reset-owner"), "{args:?}");
        assert!(run.stderr.is_empty(), "{args:?}: {}", run.stderr);
        assert!(!path.exists(), "{args:?} created the database");
    }
}
