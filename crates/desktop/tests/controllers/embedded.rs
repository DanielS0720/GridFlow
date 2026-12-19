use std::path::{Path, PathBuf};
use std::time::Duration;

use gridflow_client::ApiClient;
use gridflow_desktop::embedded::{EmbedError, EmbeddedApi};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, SqliteConnection};
use tempfile::TempDir;
use tokio::net::TcpStream;

async fn health_initialized(api: &EmbeddedApi) -> bool {
    let client = ApiClient::new(api.base_url()).unwrap();
    client.health().await.unwrap().initialized
}

fn database_in(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join(name)
}

async fn add_future_migration(path: &Path) {
    let options = SqliteConnectOptions::new().filename(path);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (99, 'from a newer gridflow', 1, x'00', 0)",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn embedded_api_answers_health_on_loopback() {
    let dir = TempDir::new().unwrap();
    let api = EmbeddedApi::start(&database_in(&dir, "books.db"), None)
        .await
        .unwrap();

    let url = api.base_url();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_ne!(url.port(), Some(0));
    assert!(!health_initialized(&api).await);

    api.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn database_path_with_spaces_and_accents() {
    let dir = TempDir::new().unwrap();
    let folder = dir.path().join("Contabilidad de José Año 2027");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("libro mayor ñandú.db");

    let api = EmbeddedApi::start(&path, None).await.unwrap();
    assert!(!health_initialized(&api).await);
    api.stop().await.unwrap();

    assert!(path.is_file());
    let again = EmbeddedApi::start(&path, None).await.unwrap();
    assert!(!health_initialized(&again).await);
    again.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_releases_the_port_and_file() {
    let dir = TempDir::new().unwrap();
    let path = database_in(&dir, "books.db");
    let api = EmbeddedApi::start(&path, None).await.unwrap();
    let addr = api.addr();
    let client = ApiClient::new(api.base_url()).unwrap();
    assert!(!client.health().await.unwrap().initialized);

    tokio::time::timeout(Duration::from_secs(6), api.stop())
        .await
        .unwrap()
        .unwrap();

    assert!(TcpStream::connect(addr).await.is_err());
    assert!(client.health().await.is_err());
    let moved = database_in(&dir, "moved.db");
    std::fs::rename(&path, &moved).unwrap();
    assert!(moved.is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn newer_database_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = database_in(&dir, "books.db");
    EmbeddedApi::start(&path, None)
        .await
        .unwrap()
        .stop()
        .await
        .unwrap();
    add_future_migration(&path).await;
    let before = std::fs::read(&path).unwrap();

    let refused = EmbeddedApi::start(&path, None).await.err();

    assert_eq!(refused, Some(EmbedError::DatabaseTooNew));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["books.db".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_starts_on_two_files_get_two_ports() {
    let dir = TempDir::new().unwrap();
    let first = EmbeddedApi::start(&database_in(&dir, "one.db"), None)
        .await
        .unwrap();
    let second = EmbeddedApi::start(&database_in(&dir, "two.db"), None)
        .await
        .unwrap();

    assert_ne!(first.addr().port(), second.addr().port());
    assert!(!health_initialized(&first).await);
    assert!(!health_initialized(&second).await);

    first.stop().await.unwrap();
    second.stop().await.unwrap();
}
