mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use common::binary::Server;
use common::{ServerOptions, TestApp, spawn_app, spawn_app_with};
use futures::future::join_all;
use gridflow_api::{LoginLimiter, TrustedProxies};
use reqwest::Response;
use serde_json::{Value, json};
use tempfile::TempDir;

const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "wrong horse battery";

async fn login_from(
    app: &TestApp,
    forwarded: Option<&str>,
    username: &str,
    password: &str,
) -> Response {
    let mut request = app
        .client
        .post(app.url("/api/v1/auth/login"))
        .json(&json!({ "username": username, "password": password }));
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    request.send().await.unwrap()
}

async fn status(app: &TestApp, forwarded: Option<&str>, username: &str, password: &str) -> u16 {
    login_from(app, forwarded, username, password)
        .await
        .status()
        .as_u16()
}

async fn spawn_behind_proxy() -> TestApp {
    let app = spawn_app_with(ServerOptions {
        trusted_proxies: TrustedProxies::parse("127.0.0.0/8").unwrap(),
        ..ServerOptions::default()
    })
    .await;
    app.owner_token().await;
    app
}

#[tokio::test]
async fn sixth_attempt_is_429_even_with_the_right_password() {
    let app = spawn_app().await;
    app.owner_token().await;
    let mut answers = Vec::new();
    for names in [["daniel", " DANIEL "], ["nobody", " NOBODY "]] {
        for n in 0..5 {
            assert_eq!(status(&app, None, names[n % 2], WRONG).await, 401);
        }
        let response = login_from(&app, None, names[0], PASSWORD).await;
        assert_eq!(response.status(), 429);
        let wait: u64 = response.headers()["retry-after"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((600..=900).contains(&wait), "{wait}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "too_many_attempts");
        answers.push(body);
    }
    assert_eq!(answers[0], answers[1]);
}

#[tokio::test]
async fn parallel_attempts_do_not_get_past_the_limit() {
    let app = spawn_app().await;
    app.owner_token().await;
    let attempts = (0..30).map(|_| status(&app, None, "daniel", WRONG));
    let statuses = join_all(attempts).await;
    let checked = statuses.iter().filter(|status| **status == 401).count();
    let refused = statuses.iter().filter(|status| **status == 429).count();
    assert_eq!((checked, refused), (5, 25));
    assert_eq!(status(&app, None, "daniel", PASSWORD).await, 429);
}

#[tokio::test]
async fn another_address_can_still_log_in() {
    let app = spawn_behind_proxy().await;
    for _ in 0..5 {
        assert_eq!(
            status(&app, Some("198.51.100.7"), "daniel", WRONG).await,
            401
        );
    }
    let blocked = status(&app, Some("198.51.100.7"), "daniel", PASSWORD).await;
    assert_eq!(blocked, 429);
    let other = status(&app, Some("198.51.100.8"), "daniel", PASSWORD).await;
    assert_eq!(other, 200);
}

#[tokio::test]
async fn login_after_the_wait_works() {
    let start = Instant::now();
    let seconds = Arc::new(AtomicU64::new(0));
    let clock = Arc::clone(&seconds);
    let app = spawn_app_with(ServerOptions {
        login: LoginLimiter::with_clock(move || {
            start + Duration::from_secs(clock.load(Ordering::SeqCst))
        }),
        ..ServerOptions::default()
    })
    .await;
    app.owner_token().await;
    for _ in 0..5 {
        assert_eq!(status(&app, None, "daniel", WRONG).await, 401);
    }
    seconds.store(899, Ordering::SeqCst);
    let response = login_from(&app, None, "daniel", PASSWORD).await;
    assert_eq!(response.status(), 429);
    assert_eq!(response.headers()["retry-after"], "1");
    seconds.store(900, Ordering::SeqCst);
    assert_eq!(status(&app, None, "daniel", PASSWORD).await, 200);
}

#[tokio::test]
async fn forged_header_does_not_evade_the_limit() {
    let direct = spawn_app().await;
    direct.owner_token().await;
    let proxied = spawn_behind_proxy().await;
    for n in 0..5 {
        let forged = format!("192.0.2.{n}");
        assert_eq!(status(&direct, Some(&forged), "daniel", WRONG).await, 401);
        let appended = format!("{forged}, 198.51.100.7");
        assert_eq!(
            status(&proxied, Some(&appended), "daniel", WRONG).await,
            401
        );
    }
    let forged = status(&direct, Some("192.0.2.99"), "daniel", PASSWORD).await;
    assert_eq!(forged, 429);
    let appended = Some("192.0.2.99, 198.51.100.7");
    assert_eq!(status(&proxied, appended, "daniel", PASSWORD).await, 429);
}

async fn log_of_forwarded_logins(proxies: &str) -> String {
    let dir = TempDir::new().unwrap();
    let server = Server::start(dir.path(), &[("GRIDFLOW_TRUSTED_PROXIES", proxies)]);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for _ in 0..2 {
        let answer = client
            .post(server.url("/api/v1/auth/login"))
            .header("x-forwarded-for", "198.51.100.7")
            .json(&json!({ "username": "daniel", "password": WRONG }))
            .send()
            .await
            .unwrap();
        assert!(answer.status().is_client_error());
    }
    server.stop()
}

#[tokio::test]
async fn an_unlisted_proxy_is_logged_once() {
    let log = log_of_forwarded_logins("").await;
    assert_eq!(log.matches("GRIDFLOW_TRUSTED_PROXIES").count(), 1, "{log}");
    assert!(log.contains("127.0.0.1 sent"), "{log}");
    assert!(!log.contains("198.51.100.7"), "{log}");
    let log = log_of_forwarded_logins("127.0.0.1").await;
    assert!(!log.contains("GRIDFLOW_TRUSTED_PROXIES"), "{log}");
}
