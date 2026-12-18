mod common;

use common::{TestApp, spawn_app};
use gridflow_api::auth::password::verify_password;
use reqwest::{Method, Response};
use serde_json::{Value, json};

const OWNER_PASSWORD: &str = "correct horse battery";
const USER_PASSWORD: &str = "another good password";

async fn setup(app: &TestApp) {
    let response = app
        .client
        .post(app.url("/api/v1/setup"))
        .json(&json!({
            "business_name": "Acme Supplies",
            "base_currency": "MXN",
            "username": "daniel",
            "display_name": "Daniel Suarez",
            "password": OWNER_PASSWORD,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
}

async fn login(app: &TestApp, username: &str, password: &str) -> Response {
    app.client
        .post(app.url("/api/v1/auth/login"))
        .json(&json!({ "username": username, "password": password }))
        .send()
        .await
        .unwrap()
}

async fn token_for(app: &TestApp, username: &str, password: &str) -> String {
    let response = login(app, username, password).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["token"].as_str().unwrap().to_owned()
}

async fn owner_token(app: &TestApp) -> String {
    setup(app).await;
    token_for(app, "daniel", OWNER_PASSWORD).await
}

async fn call(app: &TestApp, method: Method, path: &str, token: &str, body: &Value) -> Response {
    app.client
        .request(method, app.url(path))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap()
}

async fn list(app: &TestApp, token: &str) -> Response {
    app.client
        .get(app.url("/api/v1/users"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

async fn me(app: &TestApp, token: &str) -> Response {
    app.client
        .get(app.url("/api/v1/auth/me"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

async fn own_id(app: &TestApp, token: &str) -> String {
    let body: Value = me(app, token).await.json().await.unwrap();
    body["user"]["id"].as_str().unwrap().to_owned()
}

async fn create(app: &TestApp, token: &str, body: &Value) -> Response {
    call(app, Method::POST, "/api/v1/users", token, body).await
}

async fn patch(app: &TestApp, token: &str, id: &str, body: &Value) -> Response {
    call(
        app,
        Method::PATCH,
        &format!("/api/v1/users/{id}"),
        token,
        body,
    )
    .await
}

fn new_user(username: &str, role: &str) -> Value {
    json!({
        "username": username,
        "display_name": "Maria Lopez",
        "password": USER_PASSWORD,
        "role": role,
    })
}

async fn create_user(app: &TestApp, token: &str, username: &str, role: &str) -> String {
    let response = create(app, token, &new_user(username, role)).await;
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.unwrap();
    body["user"]["id"].as_str().unwrap().to_owned()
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

async fn usernames(app: &TestApp, token: &str) -> Vec<String> {
    let response = list(app, token).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let mut names: Vec<String> = body["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|user| user["username"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn the_owner_creates_a_viewer_who_logs_in_but_cannot_manage_users() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let response = create(&app, &owner, &new_user("maria", "viewer")).await;
    assert_eq!(response.status(), 201);
    let text = response.text().await.unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body.as_object().unwrap().len(), 1);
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
    assert_eq!(user["username"], "maria");
    assert_eq!(user["display_name"], "Maria Lopez");
    assert_eq!(user["role"], "viewer");
    assert_eq!(user["active"], true);
    assert!(!text.contains("argon2"));
    assert!(!text.contains(USER_PASSWORD));

    let viewer = token_for(&app, "maria", USER_PASSWORD).await;
    assert_eq!(me(&app, &viewer).await.status(), 200);
    assert_error(list(&app, &viewer).await, 403, "forbidden").await;
}

#[tokio::test]
async fn a_created_user_has_a_real_hash_that_the_api_never_returns() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "maria", "bookkeeper").await;
    let (user, hash) = app
        .store()
        .credentials_by_username("maria")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user.username, "maria");
    assert!(hash.starts_with("$argon2id$"));
    assert!(verify_password(USER_PASSWORD, &hash));
    assert!(!verify_password(OWNER_PASSWORD, &hash));

    let listing = list(&app, &owner).await.text().await.unwrap();
    assert!(!listing.contains("argon2"));
    assert!(!listing.contains("password"));
    let id = user.id.to_string();
    let updated = patch(&app, &owner, &id, &json!({ "role": "viewer" }))
        .await
        .text()
        .await
        .unwrap();
    assert!(!updated.contains("argon2"));
    assert!(!updated.contains("password"));
}

#[tokio::test]
async fn the_username_is_normalized_when_a_user_is_created() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let response = create(&app, &owner, &new_user("  Maria.Lopez ", "viewer")).await;
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["user"]["username"], "maria.lopez");
    token_for(&app, "MARIA.LOPEZ", USER_PASSWORD).await;
}

#[tokio::test]
async fn listing_returns_every_user_including_inactive_ones() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let maria = create_user(&app, &owner, "maria", "viewer").await;
    create_user(&app, &owner, "pedro", "bookkeeper").await;
    patch(&app, &owner, &maria, &json!({ "active": false })).await;

    let response = list(&app, &owner).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body.as_object().unwrap().len(), 1);
    let users = body["users"].as_array().unwrap();
    assert_eq!(users.len(), 3);
    let by_name = |name: &str| users.iter().find(|u| u["username"] == name).unwrap();
    assert_eq!(by_name("daniel")["role"], "owner");
    assert_eq!(by_name("pedro")["role"], "bookkeeper");
    assert_eq!(by_name("maria")["active"], false);
    assert!(users.iter().all(|u| u.get("password_hash").is_none()));
}

#[tokio::test]
async fn deactivating_a_user_ends_their_session_and_blocks_their_login() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = create_user(&app, &owner, "maria", "viewer").await;
    let viewer = token_for(&app, "maria", USER_PASSWORD).await;
    assert_eq!(me(&app, &viewer).await.status(), 200);

    let response = patch(&app, &owner, &id, &json!({ "active": false })).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["user"]["id"], id.as_str());
    assert_eq!(body["user"]["active"], false);
    assert_eq!(body["user"]["role"], "viewer");

    assert_unauthenticated(me(&app, &viewer).await).await;
    assert_error(
        login(&app, "maria", USER_PASSWORD).await,
        401,
        "invalid_credentials",
    )
    .await;

    let response = patch(&app, &owner, &id, &json!({ "active": true })).await;
    assert_eq!(response.status(), 200);
    token_for(&app, "maria", USER_PASSWORD).await;
}

#[tokio::test]
async fn changing_a_role_revokes_the_old_token_and_the_new_login_has_the_new_role() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = create_user(&app, &owner, "maria", "viewer").await;
    let old = token_for(&app, "maria", USER_PASSWORD).await;

    let response = patch(&app, &owner, &id, &json!({ "role": "bookkeeper" })).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["user"]["role"], "bookkeeper");
    assert_eq!(body["user"]["active"], true);

    assert_unauthenticated(list(&app, &old).await).await;
    let login = login(&app, "maria", USER_PASSWORD).await;
    assert_eq!(login.status(), 200);
    let login: Value = login.json().await.unwrap();
    assert_eq!(login["user"]["role"], "bookkeeper");
    let fresh = login["token"].as_str().unwrap();
    assert_error(list(&app, fresh).await, 403, "forbidden").await;
}

#[tokio::test]
async fn an_empty_patch_changes_nothing_and_keeps_sessions() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = create_user(&app, &owner, "maria", "viewer").await;
    let viewer = token_for(&app, "maria", USER_PASSWORD).await;

    let response = patch(&app, &owner, &id, &json!({})).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["user"]["role"], "viewer");
    assert_eq!(body["user"]["active"], true);
    assert_error(list(&app, &viewer).await, 403, "forbidden").await;
}

#[tokio::test]
async fn the_sole_owner_cannot_demote_or_deactivate_themselves() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = own_id(&app, &owner).await;

    for body in [
        json!({ "role": "viewer" }),
        json!({ "role": "bookkeeper" }),
        json!({ "active": false }),
        json!({ "role": "viewer", "active": false }),
    ] {
        assert_error(patch(&app, &owner, &id, &body).await, 409, "last_owner").await;
    }
    assert_eq!(list(&app, &owner).await.status(), 200);
    let response = patch(&app, &owner, &id, &json!({ "role": "owner" })).await;
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn once_there_is_a_second_owner_an_owner_can_be_demoted() {
    let app = spawn_app().await;
    let first = owner_token(&app).await;
    let second_id = create_user(&app, &first, "maria", "owner").await;
    let second = token_for(&app, "maria", USER_PASSWORD).await;
    assert_eq!(list(&app, &second).await.status(), 200);

    let response = patch(&app, &first, &second_id, &json!({ "role": "viewer" })).await;
    assert_eq!(response.status(), 200);
    assert_unauthenticated(list(&app, &second).await).await;

    let first_id = own_id(&app, &first).await;
    assert_error(
        patch(&app, &first, &first_id, &json!({ "role": "viewer" })).await,
        409,
        "last_owner",
    )
    .await;
}

#[tokio::test]
async fn a_duplicate_username_is_a_conflict_whatever_its_case_or_spacing() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "maria", "viewer").await;
    for username in ["maria", "MARIA", "Maria", " maria ", "DANIEL"] {
        let response = create(&app, &owner, &new_user(username, "viewer")).await;
        assert_error(response, 409, "username_taken").await;
    }
    assert_eq!(usernames(&app, &owner).await, ["daniel", "maria"]);
}

#[tokio::test]
async fn only_the_owner_may_manage_users() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let target = create_user(&app, &owner, "pedro", "viewer").await;
    create_user(&app, &owner, "maria", "bookkeeper").await;
    let bookkeeper = token_for(&app, "maria", USER_PASSWORD).await;

    assert_error(list(&app, &bookkeeper).await, 403, "forbidden").await;
    assert_error(
        create(&app, &bookkeeper, &new_user("ana", "viewer")).await,
        403,
        "forbidden",
    )
    .await;
    assert_error(
        patch(&app, &bookkeeper, &target, &json!({ "active": false })).await,
        403,
        "forbidden",
    )
    .await;
    assert_error(
        create(&app, &bookkeeper, &json!({ "nonsense": true })).await,
        403,
        "forbidden",
    )
    .await;
    assert_error(
        patch(
            &app,
            &bookkeeper,
            "00000000-0000-0000-0000-000000000000",
            &json!({ "role": "emperor" }),
        )
        .await,
        403,
        "forbidden",
    )
    .await;
    assert_error(
        patch(&app, &bookkeeper, "not-a-uuid", &json!({})).await,
        403,
        "forbidden",
    )
    .await;

    assert_eq!(usernames(&app, &owner).await, ["daniel", "maria", "pedro"]);
    let users: Value = list(&app, &owner).await.json().await.unwrap();
    let pedro = users["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "pedro")
        .unwrap();
    assert_eq!(pedro["active"], true);
}

#[tokio::test]
async fn authentication_comes_before_everything_else() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = create_user(&app, &owner, "maria", "viewer").await;
    let patch_path = format!("/api/v1/users/{id}");
    for (method, path) in [
        (Method::GET, "/api/v1/users"),
        (Method::POST, "/api/v1/users"),
        (Method::PATCH, patch_path.as_str()),
        (Method::PATCH, "/api/v1/users/not-a-uuid"),
    ] {
        let without = app
            .client
            .request(method.clone(), app.url(path))
            .json(&json!({ "nonsense": true }))
            .send()
            .await
            .unwrap();
        assert_unauthenticated(without).await;
        let wrong = call(&app, method, path, "not-a-real-token", &json!({})).await;
        assert_unauthenticated(wrong).await;
    }
}

#[tokio::test]
async fn the_routes_are_not_available_before_setup() {
    let app = spawn_app().await;
    for (method, path) in [
        (Method::GET, "/api/v1/users"),
        (Method::POST, "/api/v1/users"),
        (
            Method::PATCH,
            "/api/v1/users/00000000-0000-0000-0000-000000000000",
        ),
    ] {
        let response = call(&app, method, path, "token", &json!({})).await;
        assert_error(response, 409, "not_initialized").await;
    }
}

#[tokio::test]
async fn patching_an_unknown_user_is_not_found_and_a_malformed_id_is_invalid() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let unknown = "018f0000-0000-7000-8000-000000000000";
    assert_error(
        patch(&app, &owner, unknown, &json!({ "active": false })).await,
        404,
        "not_found",
    )
    .await;
    assert_error(
        patch(&app, &owner, unknown, &json!({})).await,
        404,
        "not_found",
    )
    .await;
    for id in ["not-a-uuid", "123", "maria"] {
        assert_error(
            patch(&app, &owner, id, &json!({ "active": false })).await,
            422,
            "validation_error",
        )
        .await;
    }
}

#[tokio::test]
async fn invalid_bodies_are_rejected_and_create_nothing() {
    let app = spawn_app().await;
    let owner = owner_token(&app).await;
    let id = create_user(&app, &owner, "pedro", "viewer").await;
    let with = |field: &str, value: Value| {
        let mut body = new_user("maria", "viewer");
        body[field] = value;
        body
    };
    let without = |field: &str| {
        let mut body = new_user("maria", "viewer");
        body.as_object_mut().unwrap().remove(field);
        body
    };
    let invalid_creates = [
        with("role", json!("emperor")),
        with("role", json!("Owner")),
        with("role", json!("")),
        with("role", json!(1)),
        with("role", Value::Null),
        with("username", json!("ab")),
        with("username", json!("a b")),
        with("username", json!("x".repeat(33))),
        with("display_name", json!("   ")),
        with("display_name", json!("x".repeat(101))),
        with("password", json!("short")),
        with("password", json!("x".repeat(129))),
        without("username"),
        without("display_name"),
        without("password"),
        without("role"),
        json!([]),
        json!("maria"),
    ];
    for body in invalid_creates {
        assert_error(create(&app, &owner, &body).await, 422, "validation_error").await;
    }
    let malformed = app
        .client
        .post(app.url("/api/v1/users"))
        .bearer_auth(&owner)
        .header("content-type", "application/json")
        .body("{ nope")
        .send()
        .await
        .unwrap();
    assert_error(malformed, 422, "validation_error").await;
    assert_eq!(usernames(&app, &owner).await, ["daniel", "pedro"]);

    for body in [
        json!({ "role": "emperor" }),
        json!({ "role": "Viewer" }),
        json!({ "role": 7 }),
        json!({ "active": "yes" }),
        json!({ "active": 1 }),
        json!([]),
    ] {
        assert_error(
            patch(&app, &owner, &id, &body).await,
            422,
            "validation_error",
        )
        .await;
    }
}

#[tokio::test]
async fn the_openapi_document_describes_the_user_routes() {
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
    let routes = [
        ("/api/v1/users", "get", "200", false),
        ("/api/v1/users", "post", "201", true),
        ("/api/v1/users/{id}", "patch", "200", true),
    ];
    for (path, method, success, has_body) in routes {
        let operation = &spec["paths"][path][method];
        assert!(operation.is_object(), "{method} {path}");
        assert!(operation["security"][0]["bearer"].is_array(), "{path}");
        assert_eq!(operation["requestBody"].is_object(), has_body, "{path}");
        for status in [success, "401", "403", "409", "500"] {
            assert!(
                operation["responses"][status].is_object(),
                "{method} {path} {status}"
            );
        }
    }
    for (path, method) in [("/api/v1/users", "post"), ("/api/v1/users/{id}", "patch")] {
        assert!(spec["paths"][path][method]["responses"]["422"].is_object());
    }
    assert!(spec["paths"]["/api/v1/users/{id}"]["patch"]["responses"]["404"].is_object());
    let schemas = &spec["components"]["schemas"];
    for name in [
        "CreateUserRequest",
        "CreateUserResponse",
        "UpdateUserRequest",
        "UpdateUserResponse",
        "UsersResponse",
        "UserDto",
    ] {
        assert!(schemas[name].is_object(), "{name}");
    }
    assert_eq!(
        schemas["CreateUserRequest"]["properties"]["password"]["writeOnly"],
        true
    );
    assert!(!spec.to_string().contains("password_hash"));
}
