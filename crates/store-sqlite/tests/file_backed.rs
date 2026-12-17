use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDate;
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{BusinessSettings, NewUser, Role, Store, StoreError};
use gridflow_store_sqlite::SqliteStore;
use sqlx::{Connection, SqliteConnection};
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

#[tokio::test]
async fn a_failure_after_the_header_rolls_the_whole_post_back() {
    let dir = scratch_dir();
    let url = url(&dir.join("books.db"));
    let store = SqliteStore::connect(&url).await.unwrap();
    let mut admin = SqliteConnection::connect(&url).await.unwrap();
    sqlx::raw_sql(
        "CREATE TRIGGER refuse_second_line BEFORE INSERT ON journal_lines
         WHEN NEW.line_no = 1
         BEGIN SELECT RAISE(ABORT, 'injected failure'); END",
    )
    .execute(&mut admin)
    .await
    .unwrap();

    let cash = AccountRef::Money(Uuid::from_u128(1));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let line = |account: &AccountRef, debit, credit| JournalLine {
        account: account.clone(),
        debit,
        credit,
        category_id: None,
    };
    let entry = JournalEntry::new(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        "refused on its second line".to_owned(),
        vec![line(&cash, 100, 0), line(&revenue, 0, 100)],
    )
    .unwrap();

    assert!(matches!(
        store.post_journal_entry(&entry).await,
        Err(StoreError::Backend(_))
    ));
    assert_eq!(
        store.journal_entry(entry.id).await,
        Err(StoreError::NotFound)
    );
    let headers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM journal_entries")
        .fetch_one(&mut admin)
        .await
        .unwrap();
    let lines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM journal_lines")
        .fetch_one(&mut admin)
        .await
        .unwrap();
    assert_eq!(
        (headers, lines),
        (0, 0),
        "nothing is left after the rollback"
    );
    admin.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}
