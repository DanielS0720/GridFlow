mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use common::{TestApp, spawn_app};
use gridflow_api::auth::SESSION_TTL;
use gridflow_api::auth::password::hash_password;
use gridflow_api::auth::token::{hash_token, new_token};
use gridflow_store::{NewUser, Role};
use reqwest::{Method, Response};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const OTHER_PASSWORD: &str = "another good password";

async fn setup(app: &TestApp) {
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .json(&json!({
            "business_name": "Acme Supplies",
            "base_currency": "MXN",
            "username": "daniel",
            "display_name": "Daniel Suarez",
            "password": PASSWORD,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
}

async fn login_request(
    app: &TestApp,
    username: &str,
    password: &str,
    user_agent: Option<&str>,
) -> Response {
    let mut request = app
        .client
        .post(app.url("/api/v1/auth/login"))
        .json(&json!({ "username": username, "password": password }));
    if let Some(user_agent) = user_agent {
        request = request.header("user-agent", user_agent);
    }
    request.send().await.unwrap()
}

async fn login_token(app: &TestApp, user_agent: Option<&str>) -> String {
    let response = login_request(app, "daniel", PASSWORD, user_agent).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["token"].as_str().unwrap().to_owned()
}

async fn call(app: &TestApp, method: Method, path: &str, token: &str) -> Response {
    app.client
        .request(method, app.url(path))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

async fn get(app: &TestApp, path: &str, token: &str) -> Response {
    call(app, Method::GET, path, token).await
}

async fn sessions(app: &TestApp, token: &str) -> Vec<Value> {
    let response = get(app, "/api/v1/auth/sessions", token).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["sessions"].as_array().unwrap().clone()
}

async fn assert_error(response: Response, status: u16, code: &str) {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], code);
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
}

async fn assert_unauthenticated(response: Response) {
    assert_eq!(response.status(), 401);
    assert_eq!(response.headers()["www-authenticate"], "Bearer");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "unauthenticated");
}

async fn create_bookkeeper(app: &TestApp) -> Uuid {
    let user = app
        .store()
        .create_user(NewUser {
            username: "maria".into(),
            display_name: "Maria Lopez".into(),
            password_hash: hash_password(OTHER_PASSWORD).unwrap(),
            role: Role::Bookkeeper,
        })
        .await
        .unwrap();
    user.id
}

#[tokio::test]
async fn login_returns_a_token_that_authenticates() {
    let app = spawn_app().await;
    setup(&app).await;
    let before = Utc::now();
    let response = login_request(&app, "daniel", PASSWORD, None).await;
    let after = Utc::now();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value = response.json().await.unwrap();
    let mut keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["expires_at", "token", "user"]);
    let token = body["token"].as_str().unwrap();
    assert_eq!(token.len(), 43);
    assert!(hash_token(token).is_some());
    assert_eq!(body["user"]["username"], "daniel");
    assert_eq!(body["user"]["role"], "owner");
    assert!(body["user"].get("password_hash").is_none());
    let expires_at: DateTime<Utc> = serde_json::from_value(body["expires_at"].clone()).unwrap();
    assert!(expires_at >= before + SESSION_TTL - Duration::seconds(2));
    assert!(expires_at <= after + SESSION_TTL + Duration::seconds(2));

    let me = get(&app, "/api/v1/auth/me", token).await;
    assert_eq!(me.status(), 200);
    let me: Value = me.json().await.unwrap();
    assert_eq!(me["user"], body["user"]);
    assert_eq!(me.as_object().unwrap().len(), 1);
}

#[test]
fn a_session_lasts_thirty_days() {
    assert_eq!(SESSION_TTL, Duration::days(30));
}

#[tokio::test]
async fn every_login_gets_its_own_token() {
    let app = spawn_app().await;
    setup(&app).await;
    let first = login_token(&app, None).await;
    let second = login_token(&app, None).await;
    assert_ne!(first, second);
}

#[tokio::test]
async fn the_username_is_trimmed_and_case_insensitive() {
    let app = spawn_app().await;
    setup(&app).await;
    let response = login_request(&app, "  DANIEL ", PASSWORD, None).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["user"]["username"], "daniel");
}

#[tokio::test]
async fn a_failed_login_never_says_why() {
    let app = spawn_app().await;
    setup(&app).await;
    let maria = create_bookkeeper(&app).await;
    app.store()
        .update_user(maria, None, Some(false))
        .await
        .unwrap();
    let long_password = "x".repeat(129);
    let long_username = "u".repeat(200);
    let attempts = [
        ("nobody", PASSWORD),
        ("daniel", "wrong password!"),
        ("maria", OTHER_PASSWORD),
        ("maria", "wrong password!"),
        ("", PASSWORD),
        ("   ", PASSWORD),
        ("daniel", ""),
        ("daniel", long_password.as_str()),
        (long_username.as_str(), PASSWORD),
    ];
    let mut bodies = Vec::new();
    for (username, password) in attempts {
        let response = login_request(&app, username, password, None).await;
        assert_eq!(response.status(), 401, "{username:?}");
        assert!(response.headers().get("www-authenticate").is_none());
        bodies.push(response.bytes().await.unwrap());
    }
    let expected: Value = serde_json::from_slice(&bodies[0]).unwrap();
    assert_eq!(expected["code"], "invalid_credentials");
    for body in &bodies {
        assert_eq!(body, &bodies[0]);
    }
}

#[tokio::test]
async fn an_inactive_user_cannot_log_in_or_keep_a_session() {
    let app = spawn_app().await;
    setup(&app).await;
    let maria = create_bookkeeper(&app).await;
    let response = login_request(&app, "maria", OTHER_PASSWORD, None).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let token = body["token"].as_str().unwrap().to_owned();
    assert_eq!(get(&app, "/api/v1/auth/me", &token).await.status(), 200);
    app.store()
        .update_user(maria, None, Some(false))
        .await
        .unwrap();
    assert_unauthenticated(get(&app, "/api/v1/auth/me", &token).await).await;
    let response = login_request(&app, "maria", OTHER_PASSWORD, None).await;
    assert_error(response, 401, "invalid_credentials").await;
}

#[tokio::test]
async fn malformed_login_bodies_are_json_validation_errors() {
    let app = spawn_app().await;
    setup(&app).await;
    let url = app.url("/api/v1/auth/login");
    let response = app
        .client
        .post(&url)
        .header("content-type", "application/json")
        .body("{ nope")
        .send()
        .await
        .unwrap();
    assert_error(response, 422, "validation_error").await;
    for body in [
        json!({}),
        json!({ "username": "daniel" }),
        json!({ "password": PASSWORD }),
        json!({ "username": 1, "password": PASSWORD }),
        json!({ "username": "daniel", "password": null }),
    ] {
        let response = app.client.post(&url).json(&body).send().await.unwrap();
        assert_error(response, 422, "validation_error").await;
    }
}

#[tokio::test]
async fn the_wrong_method_on_login_is_a_json_405() {
    let app = spawn_app().await;
    let response = app
        .client
        .get(app.url("/api/v1/auth/login"))
        .send()
        .await
        .unwrap();
    assert_error(response, 405, "method_not_allowed").await;
}

#[tokio::test]
async fn missing_and_invalid_tokens_are_unauthenticated() {
    let app = spawn_app().await;
    setup(&app).await;
    let token = login_token(&app, None).await;
    let unknown = new_token().0;
    let zeroes = "A".repeat(43);
    let long = "a".repeat(10_000);
    let headers: Vec<Option<String>> = vec![
        None,
        Some(String::new()),
        Some("Bearer".into()),
        Some("Bearer ".into()),
        Some("Bearer garbage".into()),
        Some(format!("Bearer {unknown}")),
        Some(format!("Bearer {zeroes}")),
        Some(format!("Bearer {long}")),
        Some(format!("Bearer {token} extra")),
        Some(format!("Bearer {}", &token[..42])),
        Some(format!("Bearer {token}=")),
        Some(format!("Token {token}")),
        Some(format!("Basic {token}")),
        Some(token.clone()),
    ];
    for header in headers {
        let mut request = app.client.get(app.url("/api/v1/auth/me"));
        if let Some(header) = &header {
            request = request.header("authorization", header);
        }
        assert_unauthenticated(request.send().await.unwrap()).await;
    }
    let response = app
        .client
        .get(app.url("/api/v1/auth/me"))
        .header("authorization", format!("Bearer {token}"))
        .header("authorization", format!("Bearer {unknown}"))
        .send()
        .await
        .unwrap();
    assert_unauthenticated(response).await;
}

#[tokio::test]
async fn the_bearer_scheme_is_case_insensitive() {
    let app = spawn_app().await;
    setup(&app).await;
    let token = login_token(&app, None).await;
    for scheme in ["Bearer", "bearer", "BEARER", "bEaReR"] {
        let response = app
            .client
            .get(app.url("/api/v1/auth/me"))
            .header("authorization", format!("{scheme} {token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{scheme}");
    }
}

#[tokio::test]
async fn logout_revokes_only_the_current_session() {
    let app = spawn_app().await;
    setup(&app).await;
    let first = login_token(&app, None).await;
    let second = login_token(&app, None).await;
    let response = call(&app, Method::POST, "/api/v1/auth/logout", &first).await;
    assert_eq!(response.status(), 204);
    assert!(response.bytes().await.unwrap().is_empty());
    assert_unauthenticated(get(&app, "/api/v1/auth/me", &first).await).await;
    assert_unauthenticated(call(&app, Method::POST, "/api/v1/auth/logout", &first).await).await;
    assert_eq!(get(&app, "/api/v1/auth/me", &second).await.status(), 200);
}

#[tokio::test]
async fn a_session_can_revoke_another_one() {
    let app = spawn_app().await;
    setup(&app).await;
    let a = login_token(&app, Some("agent-a")).await;
    let b = login_token(&app, Some("agent-b")).await;
    let listed = sessions(&app, &a).await;
    let other = listed
        .iter()
        .find(|session| session["user_agent"] == "agent-b")
        .unwrap();
    let path = format!("/api/v1/auth/sessions/{}", other["id"].as_str().unwrap());
    let response = call(&app, Method::DELETE, &path, &a).await;
    assert_eq!(response.status(), 204);
    assert_unauthenticated(get(&app, "/api/v1/auth/me", &b).await).await;
    assert_eq!(get(&app, "/api/v1/auth/me", &a).await.status(), 200);
    assert_eq!(sessions(&app, &a).await.len(), 1);
    assert_eq!(call(&app, Method::DELETE, &path, &a).await.status(), 204);
}

#[tokio::test]
async fn a_session_can_revoke_itself_by_id() {
    let app = spawn_app().await;
    setup(&app).await;
    let token = login_token(&app, None).await;
    let listed = sessions(&app, &token).await;
    let path = format!(
        "/api/v1/auth/sessions/{}",
        listed[0]["id"].as_str().unwrap()
    );
    assert_eq!(
        call(&app, Method::DELETE, &path, &token).await.status(),
        204
    );
    assert_unauthenticated(get(&app, "/api/v1/auth/me", &token).await).await;
}

#[tokio::test]
async fn revoking_an_unknown_or_foreign_session_is_not_found() {
    let app = spawn_app().await;
    setup(&app).await;
    create_bookkeeper(&app).await;
    let daniel = login_token(&app, None).await;
    let response = login_request(&app, "maria", OTHER_PASSWORD, None).await;
    let body: Value = response.json().await.unwrap();
    let maria = body["token"].as_str().unwrap().to_owned();
    let marias = sessions(&app, &maria).await;
    let foreign = format!(
        "/api/v1/auth/sessions/{}",
        marias[0]["id"].as_str().unwrap()
    );
    assert_error(
        call(&app, Method::DELETE, &foreign, &daniel).await,
        404,
        "not_found",
    )
    .await;
    assert_eq!(get(&app, "/api/v1/auth/me", &maria).await.status(), 200);
    let unknown = format!("/api/v1/auth/sessions/{}", Uuid::now_v7());
    assert_error(
        call(&app, Method::DELETE, &unknown, &daniel).await,
        404,
        "not_found",
    )
    .await;
}

#[tokio::test]
async fn a_malformed_session_id_is_a_json_validation_error() {
    let app = spawn_app().await;
    setup(&app).await;
    let token = login_token(&app, None).await;
    for id in ["not-a-uuid", "123", "00000000-0000-0000-0000-00000000000z"] {
        let path = format!("/api/v1/auth/sessions/{id}");
        let response = call(&app, Method::DELETE, &path, &token).await;
        assert_error(response, 422, "validation_error").await;
    }
    let response = app
        .client
        .delete(app.url("/api/v1/auth/sessions/not-a-uuid"))
        .send()
        .await
        .unwrap();
    assert_unauthenticated(response).await;
}

#[tokio::test]
async fn the_session_list_flags_the_current_session() {
    let app = spawn_app().await;
    setup(&app).await;
    let a = login_token(&app, Some("agent-a")).await;
    let b = login_token(&app, Some("agent-b")).await;
    let c = login_token(&app, None).await;
    for (token, expected) in [(&a, Some("agent-a")), (&b, Some("agent-b")), (&c, None)] {
        let listed = sessions(&app, token).await;
        assert_eq!(listed.len(), 3);
        let current: Vec<&Value> = listed
            .iter()
            .filter(|session| session["current"] == true)
            .collect();
        assert_eq!(current.len(), 1);
        match expected {
            Some(agent) => assert_eq!(current[0]["user_agent"], agent),
            None => assert!(current[0]["user_agent"].is_null()),
        }
        for session in &listed {
            let mut keys: Vec<&str> = session
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                [
                    "created_at",
                    "current",
                    "expires_at",
                    "id",
                    "last_seen_at",
                    "user_agent"
                ]
            );
            assert!(Uuid::parse_str(session["id"].as_str().unwrap()).is_ok());
            assert!(session["created_at"].is_string());
            assert!(session["expires_at"].is_string());
            assert!(session["last_seen_at"].is_string());
        }
    }
}

#[tokio::test]
async fn the_session_list_holds_only_the_callers_sessions() {
    let app = spawn_app().await;
    setup(&app).await;
    create_bookkeeper(&app).await;
    let daniel = login_token(&app, None).await;
    let response = login_request(&app, "maria", OTHER_PASSWORD, None).await;
    let body: Value = response.json().await.unwrap();
    let maria = body["token"].as_str().unwrap();
    assert_eq!(sessions(&app, &daniel).await.len(), 1);
    assert_eq!(sessions(&app, maria).await.len(), 1);
}

#[tokio::test]
async fn the_user_agent_is_stored_and_truncated() {
    let app = spawn_app().await;
    setup(&app).await;
    let long = "x".repeat(600);
    let token = login_token(&app, Some(&long)).await;
    let listed = sessions(&app, &token).await;
    assert_eq!(listed[0]["user_agent"], "x".repeat(512));
}

#[tokio::test]
async fn the_stored_session_key_is_not_the_token() {
    let app = spawn_app().await;
    setup(&app).await;
    let token = login_token(&app, None).await;
    let hash = hash_token(&token).unwrap();
    let raw: [u8; 32] = URL_SAFE_NO_PAD.decode(&token).unwrap().try_into().unwrap();
    assert_ne!(hash, raw);
    let store = app.store();
    let found = store
        .session_by_token_hash(hash, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.1.username, "daniel");
    assert!(
        store
            .session_by_token_hash(raw, Utc::now())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_token_minted_by_the_store_path_authenticates_until_it_expires() {
    let app = spawn_app().await;
    setup(&app).await;
    let (user, _) = app
        .store()
        .credentials_by_username("daniel")
        .await
        .unwrap()
        .unwrap();
    let (live, live_hash) = new_token();
    let (expired, expired_hash) = new_token();
    let now = Utc::now();
    app.store()
        .create_session(user.id, live_hash, now + Duration::hours(1), None)
        .await
        .unwrap();
    app.store()
        .create_session(user.id, expired_hash, now - Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!(get(&app, "/api/v1/auth/me", &live).await.status(), 200);
    assert_unauthenticated(get(&app, "/api/v1/auth/me", &expired).await).await;
}

#[tokio::test]
async fn nothing_works_before_setup() {
    let app = spawn_app().await;
    let garbage = new_token().0;
    let response = login_request(&app, "daniel", PASSWORD, None).await;
    assert_error(response, 409, "not_initialized").await;
    let routes = [
        (Method::GET, "/api/v1/auth/me".to_owned()),
        (Method::POST, "/api/v1/auth/logout".to_owned()),
        (Method::GET, "/api/v1/auth/sessions".to_owned()),
        (
            Method::DELETE,
            format!("/api/v1/auth/sessions/{}", Uuid::now_v7()),
        ),
    ];
    for (method, path) in routes {
        let bare = app
            .client
            .request(method.clone(), app.url(&path))
            .send()
            .await
            .unwrap();
        assert_error(bare, 409, "not_initialized").await;
        let with_token = call(&app, method, &path, &garbage).await;
        assert_error(with_token, 409, "not_initialized").await;
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_auth_routes() {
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
    let scheme = &spec["components"]["securitySchemes"]["bearer"];
    assert_eq!(scheme["type"], "http");
    assert_eq!(scheme["scheme"], "bearer");
    let login = &spec["paths"]["/api/v1/auth/login"]["post"];
    assert!(login["requestBody"].is_object());
    assert!(login["security"].is_null());
    for status in ["200", "401", "409", "422", "429"] {
        assert!(login["responses"][status].is_object(), "login {status}");
    }
    let protected = [
        ("/api/v1/auth/logout", "post", "204"),
        ("/api/v1/auth/me", "get", "200"),
        ("/api/v1/auth/sessions", "get", "200"),
        ("/api/v1/auth/sessions/{id}", "delete", "204"),
    ];
    for (path, method, success) in protected {
        let operation = &spec["paths"][path][method];
        assert!(operation.is_object(), "{method} {path}");
        assert!(operation["security"][0]["bearer"].is_array(), "{path}");
        for status in [success, "401", "409"] {
            assert!(
                operation["responses"][status].is_object(),
                "{path} {status}"
            );
        }
    }
    let revoke = &spec["paths"]["/api/v1/auth/sessions/{id}"]["delete"];
    for status in ["404", "422"] {
        assert!(revoke["responses"][status].is_object(), "{status}");
    }
    let text = spec.to_string();
    assert!(!text.contains("password_hash"));
    assert!(!text.contains("token_hash"));
}
