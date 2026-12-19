mod common;

use std::collections::HashSet;

use common::{TestApp, assert_error, engines, get};
use gridflow_api::routes::sessions::AllSessionsResponse;
use gridflow_store::Role;
use reqwest::header::CACHE_CONTROL;
use serde_json::{Value, json};
use uuid::Uuid;

const STAFF_PASSWORD: &str = "staff password ok";

async fn staff(app: &TestApp, owner: &str, role: &str) -> String {
    let (status, body) = common::post(
        app,
        "/users",
        owner,
        &json!({
            "username": role,
            "display_name": format!("Staff {role}"),
            "password": STAFF_PASSWORD,
            "role": role,
        }),
    )
    .await;
    assert_eq!(status, 201, "{}: {body}", app.engine);
    app.login(role, STAFF_PASSWORD).await
}

async fn delete(app: &TestApp, path: &str, token: &str) -> (u16, Value) {
    let response = app
        .client
        .delete(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    let body = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    };
    (status, body)
}

async fn current_session(app: &TestApp, token: &str) -> String {
    let (status, body) = get(app, "/auth/sessions", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["current"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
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

#[tokio::test]
async fn owner_lists_every_session() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = staff(&app, &owner, "bookkeeper").await;
        let viewer = staff(&app, &owner, "viewer").await;
        let owner_session = current_session(&app, &owner).await;
        let bookkeeper_session = current_session(&app, &bookkeeper).await;
        let viewer_session = current_session(&app, &viewer).await;

        let response = app
            .client
            .get(app.url("/api/v1/sessions"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{}", app.engine);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let text = response.text().await.unwrap();
        assert!(!text.contains("token_hash"));
        assert!(!text.contains("password_hash"));
        let body: AllSessionsResponse = serde_json::from_str(&text).unwrap();
        assert_eq!(body.sessions.len(), 3, "{}: {text}", app.engine);
        assert_eq!(
            body.sessions
                .iter()
                .map(|session| session.id.to_string())
                .collect::<HashSet<_>>(),
            HashSet::from([
                owner_session.clone(),
                bookkeeper_session.clone(),
                viewer_session.clone()
            ])
        );
        assert_eq!(body.sessions[0].id.to_string(), owner_session);
        for session in &body.sessions {
            let id = session.id.to_string();
            let (username, display_name, role) = if id == owner_session {
                ("daniel", "Daniel Suarez", Role::Owner)
            } else if id == bookkeeper_session {
                ("bookkeeper", "Staff bookkeeper", Role::Bookkeeper)
            } else {
                ("viewer", "Staff viewer", Role::Viewer)
            };
            assert_eq!(session.username, username);
            assert_eq!(session.display_name, display_name);
            assert_eq!(session.role, role);
            assert_eq!(session.current, id == owner_session);
            assert!(session.expires_at > session.created_at);
        }
        let users: Value = get(&app, "/users", &owner).await.1;
        let owner_id = users["users"]
            .as_array()
            .unwrap()
            .iter()
            .find(|user| user["username"] == "daniel")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(body.sessions[0].user_id.to_string(), owner_id);
    }
}

#[tokio::test]
async fn owner_closes_another_users_session() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let first = staff(&app, &owner, "bookkeeper").await;
        let second = app.login("bookkeeper", STAFF_PASSWORD).await;
        let doomed = current_session(&app, &first).await;

        let (status, _) = delete(&app, &format!("/sessions/{doomed}"), &owner).await;
        assert_eq!(status, 204, "{}", app.engine);
        assert_eq!(me_status(&app, &first).await, 401);
        assert_eq!(me_status(&app, &second).await, 200);
        assert_eq!(me_status(&app, &owner).await, 200);
        let (status, body) = get(&app, "/sessions", &owner).await;
        assert_eq!(status, 200);
        assert!(
            !body["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|session| session["id"] == doomed.as_str())
        );
        let (status, _) = delete(&app, &format!("/sessions/{doomed}"), &owner).await;
        assert_eq!(status, 204, "{}", app.engine);
    }
}

#[tokio::test]
async fn owner_closing_own_current_session_logs_out() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let own = current_session(&app, &owner).await;

        let (status, _) = delete(&app, &format!("/sessions/{own}"), &owner).await;
        assert_eq!(status, 204, "{}", app.engine);
        assert_eq!(me_status(&app, &owner).await, 401);
    }
}

#[tokio::test]
async fn non_owner_cannot_use_owner_session_routes() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = staff(&app, &owner, "bookkeeper").await;
        let viewer = staff(&app, &owner, "viewer").await;
        let owner_session = current_session(&app, &owner).await;

        for token in [&bookkeeper, &viewer] {
            assert_error(&app, get(&app, "/sessions", token).await, 403, "forbidden");
            assert_error(
                &app,
                delete(&app, &format!("/sessions/{owner_session}"), token).await,
                403,
                "forbidden",
            );
            assert_error(
                &app,
                delete(&app, "/sessions/not-a-uuid", token).await,
                403,
                "forbidden",
            );
        }
        assert_eq!(me_status(&app, &owner).await, 200);
    }
}

#[tokio::test]
async fn non_owner_cannot_revoke_another_users_session() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = staff(&app, &owner, "bookkeeper").await;
        let owner_session = current_session(&app, &owner).await;

        assert_error(
            &app,
            delete(
                &app,
                &format!("/auth/sessions/{owner_session}"),
                &bookkeeper,
            )
            .await,
            404,
            "not_found",
        );
        assert_eq!(me_status(&app, &owner).await, 200);
        let (status, body) = get(&app, "/auth/sessions", &bookkeeper).await;
        assert_eq!(status, 200);
        let sessions = body["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_ne!(sessions[0]["id"], owner_session.as_str());
    }
}

#[tokio::test]
async fn unknown_session_is_404() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let unknown = Uuid::from_u128(0xDEAD);

        assert_error(
            &app,
            delete(&app, &format!("/sessions/{unknown}"), &owner).await,
            404,
            "not_found",
        );
        assert_error(
            &app,
            delete(&app, "/sessions/not-a-uuid", &owner).await,
            422,
            "validation_error",
        );
        assert_eq!(me_status(&app, &owner).await, 200);
    }
}

#[tokio::test]
async fn openapi_documents_owner_session_routes() {
    for app in engines().await {
        let spec: Value = app
            .client
            .get(app.url("/api/v1/openapi.json"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            spec["tags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tag| tag["name"] == "sessions")
        );
        let list = &spec["paths"]["/api/v1/sessions"]["get"];
        let revoke = &spec["paths"]["/api/v1/sessions/{id}"]["delete"];
        for status in ["200", "401", "403", "409"] {
            assert!(list["responses"][status].is_object(), "list {status}");
        }
        for status in ["204", "401", "403", "404", "409", "422"] {
            assert!(revoke["responses"][status].is_object(), "revoke {status}");
        }
        assert!(list["security"][0]["bearer"].is_array());
        assert!(revoke["security"][0]["bearer"].is_array());
        assert!(!spec.to_string().contains("token_hash"));
    }
}
