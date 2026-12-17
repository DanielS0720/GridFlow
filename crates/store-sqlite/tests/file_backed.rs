use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gridflow_core::Currency;
use gridflow_store::{BusinessSettings, NewUser, Role, Store};
use gridflow_store_sqlite::SqliteStore;
use uuid::Uuid;

fn scratch_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gridflow-store-sqlite-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn file_backed_sqlite_satisfies_contract() {
    let dir = scratch_dir();
    let next = AtomicUsize::new(0);
    gridflow_store::contract::run_all(|| {
        let path = dir.join(format!("{}.db", next.fetch_add(1, Ordering::SeqCst)));
        Box::pin(async move { SqliteStore::connect(&url(&path)).await.unwrap() })
    })
    .await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn file_backed_data_survives_reconnect() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let settings = BusinessSettings {
        business_name: "Acme".to_owned(),
        base_currency: Currency::parse("MXN").unwrap(),
    };
    let owner = NewUser {
        username: "Boss".to_owned(),
        display_name: "The Boss".to_owned(),
        password_hash: "hash".to_owned(),
        role: Role::Owner,
    };

    let first = SqliteStore::connect(&url(&path)).await.unwrap();
    assert!(path.exists(), "connect creates a missing database file");
    let created = first.initialize(settings.clone(), owner).await.unwrap();
    drop(first);

    let second = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(second.is_initialized().await, Ok(true));
    assert_eq!(second.schema_version().await, Ok(1));
    assert_eq!(second.settings().await, Ok(settings));
    assert_eq!(second.user_by_id(created.id).await.unwrap(), created);
    drop(second);
    std::fs::remove_dir_all(&dir).ok();
}
