mod common;

use std::time::{Duration, Instant};

use axum::Router;
use axum::response::Html;
use axum::routing::get;
use common::{OWNER_PASSWORD, OWNER_USERNAME, setup_request, spawn_api};
use gridflow_client::{ApiClient, ClientError, Compatibility, check_compatibility};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;

#[tokio::test]
async fn health_reports_this_workspace_version_as_compatible() {
    let server = spawn_api().await;
    let client = ApiClient::new(server.url.clone()).unwrap();
    let health = client.health().await.unwrap();
    assert_eq!(health.status, "ok");
    assert!(!health.initialized);
    assert_eq!(health.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        check_compatibility(env!("CARGO_PKG_VERSION"), &health),
        Compatibility::Compatible
    );
}

#[tokio::test]
async fn setup_login_me_logout() {
    let server = spawn_api().await;
    let client = ApiClient::new(server.url.clone()).unwrap();
    let setup = client.setup(&setup_request()).await.unwrap();
    assert_eq!(setup.user.username, OWNER_USERNAME);
    assert!(client.health().await.unwrap().initialized);
    assert_eq!(client.token(), None);

    let login = client.login(OWNER_USERNAME, OWNER_PASSWORD).await.unwrap();
    assert_eq!(client.token().as_deref(), Some(login.token.as_str()));
    let clone = client.clone();
    let me = clone.me().await.unwrap();
    assert_eq!(me.user.username, OWNER_USERNAME);
    let sessions = client.sessions().await.unwrap();
    assert_eq!(sessions.sessions.len(), 1);
    assert!(sessions.sessions[0].current);

    client.logout().await.unwrap();
    assert_eq!(client.token(), None);
    assert_eq!(clone.token(), None);
    assert!(matches!(
        client.me().await.unwrap_err(),
        ClientError::Unauthenticated
    ));
}

#[tokio::test]
async fn logout_clears_the_token_even_when_the_server_answers_401() {
    let server = spawn_api().await;
    let client = ApiClient::new(server.url.clone()).unwrap();
    client.setup(&setup_request()).await.unwrap();
    client.set_token(Some("not-a-real-token".into()));
    client.logout().await.unwrap();
    assert_eq!(client.token(), None);
}

#[tokio::test]
async fn wrong_password_is_invalid_credentials() {
    let server = spawn_api().await;
    let client = ApiClient::new(server.url.clone()).unwrap();
    client.setup(&setup_request()).await.unwrap();
    let error = client
        .login(OWNER_USERNAME, "a wrong password")
        .await
        .unwrap_err();
    match &error {
        ClientError::Api {
            status,
            code,
            message,
            ..
        } => {
            assert_eq!(*status, 401);
            assert_eq!(code, "invalid_credentials");
            assert!(!message.is_empty());
        }
        other => panic!("expected invalid_credentials, got {other:?}"),
    }
    assert_eq!(error.code(), "invalid_credentials");
    assert_eq!(client.token(), None);
    let error = client.me().await.unwrap_err();
    assert!(matches!(error, ClientError::Unauthenticated));
    assert_eq!(error.code(), "unauthenticated");
}

#[tokio::test]
async fn too_many_wrong_passwords_say_how_long_to_wait() {
    let server = spawn_api().await;
    let client = ApiClient::new(server.url.clone()).unwrap();
    client.setup(&setup_request()).await.unwrap();
    for _ in 0..5 {
        let error = client.login(OWNER_USERNAME, "wrong").await.unwrap_err();
        assert_eq!(error.code(), "invalid_credentials");
    }
    let error = client
        .login(OWNER_USERNAME, OWNER_PASSWORD)
        .await
        .unwrap_err();
    let ClientError::TooManyAttempts {
        retry_after: Some(seconds),
    } = error
    else {
        panic!("expected a wait, got {error:?}");
    };
    assert!((600..=900).contains(&seconds), "{seconds}");
    assert_eq!(client.token(), None);
}

#[tokio::test]
async fn revoked_token_is_unauthenticated() {
    let server = spawn_api().await;
    let first = ApiClient::new(server.url.clone()).unwrap();
    first.setup(&setup_request()).await.unwrap();
    first.login(OWNER_USERNAME, OWNER_PASSWORD).await.unwrap();
    let second = ApiClient::new(server.url.clone()).unwrap();
    second.login(OWNER_USERNAME, OWNER_PASSWORD).await.unwrap();

    let sessions = first.sessions().await.unwrap().sessions;
    assert_eq!(sessions.len(), 2);
    let other = sessions.iter().find(|session| !session.current).unwrap();
    first.revoke_session(other.id).await.unwrap();

    assert!(matches!(
        second.me().await.unwrap_err(),
        ClientError::Unauthenticated
    ));
    assert_eq!(first.me().await.unwrap().user.username, OWNER_USERNAME);
    let error = first.revoke_session(Uuid::now_v7()).await.unwrap_err();
    assert!(matches!(&error, ClientError::Api { status: 404, .. }));
    assert_eq!(error.code(), "not_found");
}

#[tokio::test]
async fn unreachable_server_fails_fast() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let client = ApiClient::new(Url::parse(&format!("http://{address}/")).unwrap()).unwrap();
    let started = Instant::now();
    let error = client.health().await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(6));
    assert!(matches!(error, ClientError::Network(_)), "{error:?}");
    assert_eq!(error.code(), "network");
}

#[tokio::test]
async fn a_web_page_is_not_gridflow() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/api/v1/health",
        get(|| async { Html("<html><body>Welcome</body></html>") }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ApiClient::new(Url::parse(&format!("http://{address}/")).unwrap()).unwrap();
    let error = client.health().await.unwrap_err();
    assert!(matches!(error, ClientError::Decode(_)), "{error:?}");
    assert_eq!(error.code(), "decode");
}
