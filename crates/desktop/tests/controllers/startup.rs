use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::routing::{any, get};
use gridflow_api::auth::password::MAX_PASSWORD_CHARS;
use gridflow_client::{ApiClient, Compatibility, MIN_SCHEMA_VERSION};
use gridflow_desktop::controller::startup::{
    Backend, LoginNotice, SetupForm, StartupState, connect, login, logout, setup,
};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::{MemoryStore, SecretError, SecretStore};
use tempfile::TempDir;
use tokio::net::TcpListener;

#[derive(Default)]
struct KeptStore(MemoryStore);

impl SecretStore for KeptStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.0.get(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.0.set(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.delete(key)
    }

    fn persistent(&self) -> bool {
        true
    }
}

fn local_mode(dir: &TempDir) -> Mode {
    Mode::Local {
        database: dir.path().join("books.db"),
    }
}

fn form() -> SetupForm {
    SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
    }
}

async fn stop(backend: Option<Backend>) {
    if let Some(Backend::Local(api)) = backend {
        api.stop().await.unwrap();
    }
}

async fn serve_stub(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_local_start_needs_setup() {
    let dir = TempDir::new().unwrap();
    let store = MemoryStore::new();
    let (backend, _client, state) = connect(&local_mode(&dir), &store, None).await;
    assert!(matches!(backend, Some(Backend::Local(_))));
    assert!(matches!(state, StartupState::Setup), "{state:?}");
    stop(backend).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setup_then_login_then_ready() {
    let dir = TempDir::new().unwrap();
    let mode = local_mode(&dir);
    let store = KeptStore::default();
    let (backend, client, state) = connect(&mode, &store, None).await;
    assert!(matches!(state, StartupState::Setup), "{state:?}");

    let session = setup(&client, &form()).await.unwrap();
    assert_eq!(session.user.username, "daniel");
    assert_eq!(session.profile.business_name, "Ferretería López");
    assert_eq!(session.settings.base_currency.code(), "MXN");
    logout(session, &store, &mode).await;
    assert_eq!(client.token(), None);
    stop(backend).await;

    let (backend, client, state) = connect(&mode, &store, None).await;
    assert!(
        matches!(state, StartupState::Login { notice: None }),
        "{state:?}"
    );
    let wrong = login(&client, &store, &mode, "daniel", "not the password").await;
    assert_eq!(wrong.unwrap_err().code(), "invalid_credentials");
    let session = login(&client, &store, &mode, "daniel", "correct horse battery")
        .await
        .unwrap();
    assert_eq!(session.user.display_name, "Daniel Suárez");
    assert_eq!(
        store.get(&mode.secret_key()).unwrap(),
        session.client.token()
    );
    stop(backend).await;

    let (backend, _client, state) = connect(&mode, &store, None).await;
    let StartupState::Ready(ready) = state else {
        panic!("{state:?}");
    };
    assert_eq!(ready.user.username, "daniel");
    assert_eq!(ready.profile.business_name, "Ferretería López");
    stop(backend).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remembered_token_skips_login() {
    let dir = TempDir::new().unwrap();
    let mode = local_mode(&dir);
    let store = MemoryStore::new();
    let (backend, client, _) = connect(&mode, &store, None).await;
    let session = setup(&client, &form()).await.unwrap();
    store
        .set(&mode.secret_key(), &session.client.token().unwrap())
        .unwrap();
    stop(backend).await;

    let (backend, client, state) = connect(&mode, &store, None).await;
    let StartupState::Ready(ready) = state else {
        panic!("{state:?}");
    };
    assert_eq!(ready.user.username, "daniel");
    assert_eq!(client.token(), session.client.token());
    stop(backend).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoked_token_goes_to_login_with_session_ended() {
    let dir = TempDir::new().unwrap();
    let mode = local_mode(&dir);
    let store = MemoryStore::new();
    let (backend, client, _) = connect(&mode, &store, None).await;
    let session = setup(&client, &form()).await.unwrap();
    let token = session.client.token().unwrap();
    store.set(&mode.secret_key(), &token).unwrap();
    let other = ApiClient::new(client.base_url()).unwrap();
    other.set_token(Some(token));
    other.logout().await.unwrap();
    stop(backend).await;

    let (backend, client, state) = connect(&mode, &store, None).await;
    assert!(
        matches!(
            state,
            StartupState::Login {
                notice: Some(LoginNotice::SessionEnded)
            }
        ),
        "{state:?}"
    );
    assert_eq!(store.get(&mode.secret_key()).unwrap(), None);
    assert_eq!(client.token(), None);
    stop(backend).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_login_without_secure_store_shows_the_notice() {
    let dir = TempDir::new().unwrap();
    let mode = local_mode(&dir);
    let store = MemoryStore::new();
    let (backend, client, _) = connect(&mode, &store, None).await;
    let session = setup(&client, &form()).await.unwrap();
    logout(session, &store, &mode).await;
    stop(backend).await;

    let (backend, client, state) = connect(&mode, &store, None).await;
    assert!(
        matches!(
            state,
            StartupState::Login {
                notice: Some(LoginNotice::NoSecureStore)
            }
        ),
        "{state:?}"
    );
    login(&client, &store, &mode, "daniel", "correct horse battery")
        .await
        .unwrap();
    assert_eq!(store.get(&mode.secret_key()).unwrap(), None);
    stop(backend).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incompatible_remote_server() {
    let router = Router::new().route(
        "/api/v1/health",
        get(|| async {
            axum::Json(serde_json::json!({
                "status": "ok",
                "initialized": true,
                "version": "9.0.0",
                "schema_version": MIN_SCHEMA_VERSION,
                "capabilities": []
            }))
        }),
    );
    let url = serve_stub(router).await;
    let store = MemoryStore::new();
    let (backend, _, state) = connect(&Mode::Remote { url }, &store, None).await;
    assert!(matches!(backend, Some(Backend::Remote)));
    let StartupState::Incompatible(Compatibility::UpdateApp { server, app }) = state else {
        panic!("{state:?}");
    };
    assert_eq!(server, "9.0.0");
    assert_eq!(app, env!("CARGO_PKG_VERSION"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unreachable_remote_server() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let store = MemoryStore::new();
    let started = Instant::now();
    let (_, _, state) = connect(
        &Mode::Remote {
            url: format!("http://127.0.0.1:{port}"),
        },
        &store,
        None,
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(6));
    let StartupState::Unreachable { message_code } = state else {
        panic!("{state:?}");
    };
    assert_eq!(message_code, "network");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_http_remote_is_refused_before_any_request() {
    let store = MemoryStore::new();
    let (backend, _, state) = connect(
        &Mode::Remote {
            url: "http://gridflow.example.com".into(),
        },
        &store,
        None,
    )
    .await;
    assert!(backend.is_none());
    let StartupState::Unreachable { message_code } = state else {
        panic!("{state:?}");
    };
    assert_eq!(message_code, "insecure_url");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn newer_local_database_asks_to_update_the_app() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("books.db");
    gridflow_desktop::embedded::EmbeddedApi::start(&file, None)
        .await
        .unwrap()
        .stop()
        .await
        .unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&file);
    let mut conn = <sqlx::SqliteConnection as sqlx::Connection>::connect_with(&options)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (99, 'from a newer gridflow', 1, x'00', 0)",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::Connection::close(conn).await.unwrap();

    let store = MemoryStore::new();
    let (backend, _, state) = connect(&Mode::Local { database: file }, &store, None).await;
    assert!(backend.is_none());
    assert!(
        matches!(
            state,
            StartupState::Incompatible(Compatibility::UpdateApp { .. })
        ),
        "{state:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setup_form_errors() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let router = Router::new().fallback(any(move || {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            "no"
        }
    }));
    let url = serve_stub(router).await;
    let client = ApiClient::new(url.parse().unwrap()).unwrap();
    let bad = SetupForm {
        business_name: "   ".into(),
        password: "short".into(),
        password_again: "different".into(),
        ..form()
    };

    let errors = setup(&client, &bad).await.unwrap_err();

    assert_eq!(
        errors.0.into_iter().collect::<Vec<_>>(),
        vec![
            ("business_name".to_owned(), "required".to_owned()),
            ("password".to_owned(), "too_short".to_owned()),
            ("password_again".to_owned(), "mismatch".to_owned()),
        ]
    );
    let long = SetupForm {
        password: "x".repeat(MAX_PASSWORD_CHARS + 1),
        password_again: "x".repeat(MAX_PASSWORD_CHARS + 1),
        ..form()
    };
    let errors = setup(&client, &long).await.unwrap_err();
    assert_eq!(
        errors.0.get("password").map(String::as_str),
        Some("too_long")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}
