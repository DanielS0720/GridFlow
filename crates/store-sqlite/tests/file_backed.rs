use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{NaiveDate, TimeDelta, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{AdjustmentKind, BusinessSettings, NewUser, Role, Store, StoreError};
use gridflow_store_sqlite::{LATEST_SCHEMA_VERSION, SqliteStore};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{AssertSqlSafe, Connection, SqliteConnection};
use tracing_subscriber::fmt::MakeWriter;
use uuid::Uuid;

fn scratch_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gridflow-store-sqlite-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

async fn phase_1_database(path: &Path, currency: &str) {
    let migrations = path.with_extension("v1-migrations");
    std::fs::create_dir_all(&migrations).unwrap();
    std::fs::write(
        migrations.join("0001_init.sql"),
        include_str!("../migrations/0001_init.sql"),
    )
    .unwrap();
    let migrator = Migrator::new(migrations.as_path()).await.unwrap();
    let options = SqliteConnectOptions::from_str(&url(path))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    migrator.run(&mut conn).await.unwrap();
    sqlx::query("INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', ?)")
        .bind(currency)
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&migrations).unwrap();
}

async fn open_read_only(path: &Path) -> SqliteConnection {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    SqliteConnection::connect_with(&options).await.unwrap()
}

fn backups_in(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".backup-"))
        })
        .collect();
    found.sort();
    found
}

async fn owner_store(store: &SqliteStore, name: &str) {
    store
        .initialize(
            BusinessSettings::new(name.to_owned(), Currency::parse("MXN").unwrap()),
            NewUser {
                username: "owner".to_owned(),
                display_name: "Owner".to_owned(),
                password_hash: "hash".to_owned(),
                role: Role::Owner,
            },
            Vec::new(),
        )
        .await
        .unwrap();
}

async fn assert_backup_opens(store: &SqliteStore, dir: &Path, name: &str) {
    let target = dir.join(format!("{name}-copy.db"));
    store.backup_to(&target).await.unwrap();
    let copy = SqliteStore::connect_existing(&url(&target)).await.unwrap();
    assert_eq!(copy.settings().await.unwrap().business_name, name);
    assert_eq!(copy.list_users().await.unwrap().len(), 1);
    drop(copy);
}

#[tokio::test]
async fn backup_to_copies_a_file_and_an_in_memory_store() {
    let dir = scratch_dir();
    let file = SqliteStore::connect(&url(&dir.join("source.db")))
        .await
        .unwrap();
    owner_store(&file, "File Co").await;
    assert_backup_opens(&file, &dir, "File Co").await;
    let memory = SqliteStore::in_memory().await.unwrap();
    owner_store(&memory, "Memory Co").await;
    assert_backup_opens(&memory, &dir, "Memory Co").await;
    drop(file);
    drop(memory);
    std::fs::remove_dir_all(&dir).ok();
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
async fn file_backed_sqlite_satisfies_concurrent_contract() {
    let dir = scratch_dir();
    let next = AtomicUsize::new(0);
    gridflow_store::contract::run_concurrent(|| {
        let path = dir.join(format!("{}.db", next.fetch_add(1, Ordering::SeqCst)));
        Box::pin(async move { SqliteStore::connect(&url(&path)).await.unwrap() })
    })
    .await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn local_file_store_satisfies_concurrent_contract() {
    let dir = scratch_dir();
    let next = AtomicUsize::new(0);
    gridflow_store::contract::run_concurrent(|| {
        let path = dir.join(format!("{}.db", next.fetch_add(1, Ordering::SeqCst)));
        Box::pin(async move { SqliteStore::open_file(&path).await.unwrap() })
    })
    .await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn file_backed_data_survives_reconnect() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let mut settings = BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap());
    settings.closed_through = NaiveDate::from_ymd_opt(2027, 1, 31);
    settings.serial_threshold = Some(123);
    let owner = NewUser {
        username: "Boss".to_owned(),
        display_name: "The Boss".to_owned(),
        password_hash: "hash".to_owned(),
        role: Role::Owner,
    };

    let first = SqliteStore::connect(&url(&path)).await.unwrap();
    assert!(path.exists(), "connect creates a missing database file");
    let created = first
        .initialize(settings.clone(), owner, Vec::new())
        .await
        .unwrap();
    drop(first);

    let second = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(second.is_initialized().await, Ok(true));
    assert_eq!(second.schema_version().await, Ok(13));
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

#[tokio::test]
async fn backs_up_before_a_pending_migration() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    phase_1_database(&path, "MXN").await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();

    let backups = backups_in(&dir);
    assert_eq!(backups.len(), 1, "one backup is taken: {backups:?}");
    let name = backups[0].file_name().unwrap().to_str().unwrap();
    let stamp = name
        .strip_prefix("books.db.backup-v1-")
        .and_then(|rest| rest.strip_suffix(".db"))
        .unwrap_or_else(|| panic!("unexpected backup name {name}"));
    assert_eq!(stamp.len(), 16, "stamp is YYYYMMDDTHHMMSSZ: {stamp}");
    assert!(stamp.ends_with('Z') && stamp.as_bytes()[8] == b'T');
    assert!(
        stamp
            .chars()
            .filter(|c| !matches!(c, 'T' | 'Z'))
            .all(|c| c.is_ascii_digit())
    );

    let mut backup = open_read_only(&backups[0]).await;
    let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&mut backup)
        .await
        .unwrap();
    assert_eq!(version, 1);
    let business: String = sqlx::query_scalar("SELECT business_name FROM settings WHERE id = 1")
        .fetch_one(&mut backup)
        .await
        .unwrap();
    assert_eq!(business, "Acme");
    let phase_2_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'operations'",
    )
    .fetch_one(&mut backup)
    .await
    .unwrap();
    assert_eq!(phase_2_tables, 0, "the backup predates migration 2");
    backup.close().await.unwrap();

    assert_eq!(store.schema_version().await, Ok(13));
    assert_eq!(
        store.settings().await.unwrap().business_name,
        "Acme",
        "the migrated file keeps its data"
    );
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn backs_up_a_database_whose_path_has_a_quote() {
    let dir = scratch_dir().join("owner's books");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("it's.db");
    phase_1_database(&path, "MXN").await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();

    let backups = backups_in(&dir);
    assert_eq!(backups.len(), 1, "one backup is taken: {backups:?}");
    let mut backup = open_read_only(&backups[0]).await;
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings")
        .fetch_one(&mut backup)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    backup.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(dir.parent().unwrap()).ok();
}

#[tokio::test]
async fn no_backup_for_a_new_file_or_an_up_to_date_file() {
    let dir = scratch_dir();
    let path = dir.join("books.db");

    let first = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(backups_in(&dir), Vec::<PathBuf>::new(), "new file");
    drop(first);

    let second = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(second.schema_version().await, Ok(13));
    assert_eq!(backups_in(&dir), Vec::<PathBuf>::new(), "up-to-date file");
    drop(second);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn migration_2_keeps_phase_1_data() {
    let dir = scratch_dir();
    let mxn = dir.join("mxn.db");
    let usd = dir.join("usd.db");
    phase_1_database(&mxn, "MXN").await;
    phase_1_database(&usd, "USD").await;

    let mut thresholds = Vec::new();
    for path in [&mxn, &usd] {
        let store = SqliteStore::connect(&url(path)).await.unwrap();
        assert_eq!(store.settings().await.unwrap().business_name, "Acme");
        drop(store);
        let mut conn = open_read_only(path).await;
        let threshold: Option<i64> =
            sqlx::query_scalar("SELECT serial_threshold FROM settings WHERE id = 1")
                .fetch_one(&mut conn)
                .await
                .unwrap();
        let closed: Option<String> =
            sqlx::query_scalar("SELECT closed_through FROM settings WHERE id = 1")
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(closed, None, "no period is closed yet");
        thresholds.push(threshold);
        conn.close().await.unwrap();
    }

    assert_eq!(thresholds, vec![Some(5_000_000), None]);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_failed_backup_stops_the_migration_and_keeps_existing_backups() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    phase_1_database(&path, "MXN").await;
    let now = Utc::now();
    let earlier: Vec<PathBuf> = (0..3)
        .map(|seconds| {
            let stamp = (now + TimeDelta::seconds(seconds)).format("%Y%m%dT%H%M%SZ");
            let backup = dir.join(format!("books.db.backup-v1-{stamp}.db"));
            std::fs::write(&backup, b"earlier backup").unwrap();
            backup
        })
        .collect();

    let result = SqliteStore::connect(&url(&path)).await;

    assert!(
        matches!(result, Err(StoreError::Backend(_))),
        "connect refuses to migrate without a backup: {result:?}"
    );
    for backup in &earlier {
        assert_eq!(std::fs::read(backup).unwrap(), b"earlier backup");
    }
    assert_eq!(backups_in(&dir).len(), earlier.len(), "no other file");
    let mut conn = open_read_only(&path).await;
    let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(version, 1, "the database was not migrated");
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

async fn phase_2_database(path: &Path) {
    let migrations = path.with_extension("v3-migrations");
    std::fs::create_dir_all(&migrations).unwrap();
    for (name, sql) in [
        ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
        (
            "0002_buy_sell.sql",
            include_str!("../migrations/0002_buy_sell.sql"),
        ),
        (
            "0003_cancellations.sql",
            include_str!("../migrations/0003_cancellations.sql"),
        ),
    ] {
        std::fs::write(migrations.join(name), sql).unwrap();
    }
    let migrator = Migrator::new(migrations.as_path()).await.unwrap();
    let options = SqliteConnectOptions::from_str(&url(path))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    migrator.run(&mut conn).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', 'MXN');
         INSERT INTO users VALUES ('u', 'boss', 'Boss', 'h', 'owner', 1, '2023-01-01T00:00:00Z');
         INSERT INTO journal_entries VALUES ('j', '2023-01-01', '', NULL, '2023-01-01T00:00:00Z');
         INSERT INTO products (id, name, kind, serial_tracked, unit, active, created_at)
             VALUES ('00000000-0000-7000-8000-0000000000a1', 'Phone', 'resale', 1, 'pza', 1, '2023-01-01T00:00:00Z');
         INSERT INTO operations (id, kind, op_date, currency, memo, status, journal_entry_id,
                                 created_by, created_at)
             VALUES ('o', 'purchase', '2023-01-01', 'MXN', '', 'cancelled', 'j', 'u',
                     '2023-01-01T00:00:00Z');
         INSERT INTO serial_items VALUES ('s1', '00000000-0000-7000-8000-0000000000a1', 'SN-1', 100, 'cancelled');
         INSERT INTO serial_items VALUES ('s2', '00000000-0000-7000-8000-0000000000a1', 'SN-2', 200, 'in_stock');
         INSERT INTO serial_movements VALUES ('s1', 'o', 0, 'in', 100);
         INSERT INTO serial_movements VALUES ('s2', 'o', 0, 'in', 200);
         INSERT INTO cost_adjustments VALUES ('o', NULL, 's1', 5);
         INSERT INTO cost_adjustments VALUES ('o', NULL, 's2', 7);",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&migrations).unwrap();
}

#[tokio::test]
async fn migration_4_frees_cancelled_serials_and_keeps_references() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    phase_2_database(&path).await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    drop(store);

    let options = SqliteConnectOptions::from_str(&url(&path))
        .unwrap()
        .foreign_keys(true);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    let items: Vec<(String, String, String, i64, String)> =
        sqlx::query_as("SELECT id, product_id, serial, cost, status FROM serial_items ORDER BY id")
            .fetch_all(&mut conn)
            .await
            .unwrap();
    let row = |id: &str, serial: &str, cost: i64, status: &str| {
        (
            id.to_owned(),
            "00000000-0000-7000-8000-0000000000a1".to_owned(),
            serial.to_owned(),
            cost,
            status.to_owned(),
        )
    };
    assert_eq!(
        items,
        vec![
            row("s1", "SN-1", 100, "cancelled"),
            row("s2", "SN-2", 200, "in_stock")
        ]
    );
    let movements: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM serial_movements")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    let adjustments: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cost_adjustments")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!((movements, adjustments), (2, 2));
    let dangling: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&mut conn)
        .await
        .unwrap();
    assert_eq!(dangling, Vec::new(), "foreign keys still hold");

    run(
        &mut conn,
        "INSERT INTO serial_items VALUES ('s3', '00000000-0000-7000-8000-0000000000a1', 'SN-1', 300, 'in_stock')".into(),
    )
    .await
    .expect("the serial of a cancelled item is free");
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO serial_items VALUES ('s4', '00000000-0000-7000-8000-0000000000a1', 'SN-2', 400, 'in_stock')".into()
        )
        .await,
        "a live serial stays unique"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO serial_items VALUES ('s5', '00000000-0000-7000-8000-0000000000a1', 'SN-1', 500, 'sold')".into()
        )
        .await,
        "the reused serial is live again"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO serial_movements VALUES ('ghost', 'o', 1, 'in', 1)".into()
        )
        .await,
        "serial_movements still references serial_items"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO cost_adjustments VALUES ('o', NULL, 'ghost', 1)".into()
        )
        .await,
        "cost_adjustments still references serial_items"
    );
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

async fn v4_database_with_products(path: &Path, products: &[(u32, &str, Option<&str>)]) {
    let migrations = path.with_extension("v4-migrations");
    std::fs::create_dir_all(&migrations).unwrap();
    for (name, sql) in [
        ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
        (
            "0002_buy_sell.sql",
            include_str!("../migrations/0002_buy_sell.sql"),
        ),
        (
            "0003_cancellations.sql",
            include_str!("../migrations/0003_cancellations.sql"),
        ),
        (
            "0004_serial_reuse.sql",
            include_str!("../migrations/0004_serial_reuse.sql"),
        ),
    ] {
        std::fs::write(migrations.join(name), sql).unwrap();
    }
    let migrator = Migrator::new(migrations.as_path()).await.unwrap();
    let options = SqliteConnectOptions::from_str(&url(path))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    migrator.run(&mut conn).await.unwrap();
    for (number, name, sku) in products {
        sqlx::query(
            "INSERT INTO products (id, sku, name, kind, serial_tracked, unit, active, created_at)
             VALUES (?, ?, ?, 'resale', 0, 'pza', 1, '2023-01-01T00:00:00.000000Z')",
        )
        .bind(format!("00000000-0000-7000-8000-{number:012}"))
        .bind(sku)
        .bind(name)
        .execute(&mut conn)
        .await
        .unwrap();
    }
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&migrations).unwrap();
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogBuffer {
    type Writer = LogBuffer;

    fn make_writer(&'a self) -> LogBuffer {
        self.clone()
    }
}

impl LogBuffer {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn captured_logs() -> LogBuffer {
    static LOGS: OnceLock<LogBuffer> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buffer = LogBuffer::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_writer(buffer.clone())
                .with_ansi(false)
                .finish(),
        )
        .unwrap();
        buffer
    })
    .clone()
}

async fn stored_product_keys(path: &Path) -> Vec<(String, Option<String>, Option<String>)> {
    let options = SqliteConnectOptions::from_str(&url(path)).unwrap();
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    let rows = sqlx::query_as("SELECT name, sku_key, name_key FROM products ORDER BY id")
        .fetch_all(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    rows
}

#[tokio::test]
async fn backfill_renames_existing_duplicates() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v4_database_with_products(&path, &[(1, "Cable", None), (2, "CABLE", None)]).await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    let names: Vec<String> = store
        .list_products()
        .await
        .unwrap()
        .into_iter()
        .map(|product| product.name)
        .collect();
    assert_eq!(names, ["Cable", "CABLE (2)"]);
    drop(store);
    let row = |name: &str, key: &str| (name.to_owned(), None, Some(key.to_owned()));
    let expected = vec![row("Cable", "cable"), row("CABLE (2)", "cable (2)")];
    assert_eq!(stored_product_keys(&path).await, expected);

    drop(SqliteStore::connect(&url(&path)).await.unwrap());
    assert_eq!(
        stored_product_keys(&path).await,
        expected,
        "a second start changes nothing"
    );
    assert_eq!(
        backups_in(&dir).len(),
        1,
        "only the migrating start backs up"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn backfill_logs_a_warning_naming_each_renamed_product() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v4_database_with_products(
        &path,
        &[
            (9001, "Cable", None),
            (9002, "CABLE", None),
            (9003, "Other", None),
        ],
    )
    .await;
    let logs = captured_logs();
    let warned = |number: u32| {
        let id = format!("00000000-0000-7000-8000-{number:012}");
        logs.text()
            .lines()
            .filter(|line| line.contains("WARN") && line.contains(&id))
            .count()
    };

    drop(SqliteStore::connect(&url(&path)).await.unwrap());
    assert_eq!(
        (warned(9001), warned(9002), warned(9003)),
        (0, 1, 0),
        "{}",
        logs.text()
    );
    let backups = backups_in(&dir);
    let name = backups[0].file_name().unwrap().to_str().unwrap();
    assert!(logs.text().contains(name), "{}", logs.text());
    let folder = dir.file_name().unwrap().to_str().unwrap();
    assert!(!logs.text().contains(folder), "{}", logs.text());

    drop(SqliteStore::connect(&url(&path)).await.unwrap());
    assert_eq!(warned(9002), 1, "a second start warns about nothing");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn backfill_keeps_first_products_and_skips_taken_suffixes() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v4_database_with_products(
        &path,
        &[
            (1, "Cable", Some("abc-1")),
            (2, "CABLE", Some("ABC-1")),
            (3, "Cable (2)", None),
            (4, "cable ", Some("ABC-1-2")),
            (5, "Café", Some("cafe")),
            (6, "Cafe", Some("café")),
            (7, "Árbol", None),
            (8, "árbol", None),
        ],
    )
    .await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    let products = store.list_products().await.unwrap();
    let stored: Vec<(&str, Option<&str>)> = products
        .iter()
        .map(|product| (product.name.as_str(), product.sku.as_deref()))
        .collect();
    assert_eq!(
        stored,
        [
            ("Cable", Some("abc-1")),
            ("CABLE (3)", Some("ABC-1-3")),
            ("Cable (2)", None),
            ("cable (4)", Some("ABC-1-2")),
            ("Café", Some("cafe")),
            ("Cafe", Some("café")),
            ("Árbol", None),
            ("árbol (2)", None),
        ]
    );
    drop(store);

    let keys = stored_product_keys(&path).await;
    let expected: Vec<(String, Option<String>, Option<String>)> = [
        ("Cable", Some("abc-1"), "cable"),
        ("CABLE (3)", Some("abc-1-3"), "cable (3)"),
        ("Cable (2)", None, "cable (2)"),
        ("cable (4)", Some("abc-1-2"), "cable (4)"),
        ("Café", Some("cafe"), "café"),
        ("Cafe", Some("café"), "cafe"),
        ("Árbol", None, "árbol"),
        ("árbol (2)", None, "árbol (2)"),
    ]
    .into_iter()
    .map(|(name, sku, key)| {
        (
            name.to_owned(),
            sku.map(str::to_owned),
            Some(key.to_owned()),
        )
    })
    .collect();
    assert_eq!(keys, expected);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn product_keys_are_unique_indexes_in_the_file() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    drop(SqliteStore::connect(&url(&path)).await.unwrap());

    let options = SqliteConnectOptions::from_str(&url(&path))
        .unwrap()
        .foreign_keys(true);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    let insert = |id: &str, sku_key: &str, name_key: &str| {
        format!(
            "INSERT INTO products (id, name, kind, serial_tracked, unit, active, created_at, sku_key, name_key)
             VALUES ('{id}', '{id}', 'resale', 0, 'pza', 1, '2023-01-01T00:00:00Z', {sku_key}, {name_key})"
        )
    };
    run(&mut conn, insert("a", "'k'", "'one'")).await.unwrap();
    assert!(rejected(&mut conn, insert("b", "'k'", "'two'")).await);
    assert!(rejected(&mut conn, insert("c", "'other'", "'one'")).await);
    run(&mut conn, insert("d", "NULL", "'three'"))
        .await
        .unwrap();
    run(&mut conn, insert("e", "NULL", "'four'")).await.unwrap();
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

async fn v5_database_with_serials(path: &Path) {
    let migrations = path.with_extension("v5-migrations");
    std::fs::create_dir_all(&migrations).unwrap();
    for (name, sql) in [
        ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
        (
            "0002_buy_sell.sql",
            include_str!("../migrations/0002_buy_sell.sql"),
        ),
        (
            "0003_cancellations.sql",
            include_str!("../migrations/0003_cancellations.sql"),
        ),
        (
            "0004_serial_reuse.sql",
            include_str!("../migrations/0004_serial_reuse.sql"),
        ),
        (
            "0005_product_keys.sql",
            include_str!("../migrations/0005_product_keys.sql"),
        ),
    ] {
        std::fs::write(migrations.join(name), sql).unwrap();
    }
    let migrator = Migrator::new(migrations.as_path()).await.unwrap();
    let options = SqliteConnectOptions::from_str(&url(path))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    migrator.run(&mut conn).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO products (id, name, kind, serial_tracked, unit, active, created_at, name_key)
             VALUES ('00000000-0000-7000-8000-0000000000a1', 'Phone', 'resale', 1, 'pza', 1,
                     '2023-01-01T00:00:00Z', 'phone');
         INSERT INTO serial_items VALUES ('s1', '00000000-0000-7000-8000-0000000000a1', 'SN-1', 100, 'returned');
         INSERT INTO serial_items VALUES ('s2', '00000000-0000-7000-8000-0000000000a1', 'SN-2', 200, 'written_off');
         INSERT INTO serial_items VALUES ('s3', '00000000-0000-7000-8000-0000000000a1', 'SN-3', 300, 'in_stock');
         INSERT INTO serial_items VALUES ('s4', '00000000-0000-7000-8000-0000000000a1', 'SN-4', 400, 'sold');
         INSERT INTO serial_items VALUES ('s5', '00000000-0000-7000-8000-0000000000a1', 'SN-5', 500, 'cancelled');",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&migrations).unwrap();
}

#[tokio::test]
async fn migration_6_frees_returned_and_written_off_serials() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v5_database_with_serials(&path).await;
    {
        let options = SqliteConnectOptions::from_str(&url(&path))
            .unwrap()
            .foreign_keys(true);
        let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
        assert!(
            rejected(
                &mut conn,
                "INSERT INTO serial_items VALUES ('x', '00000000-0000-7000-8000-0000000000a1', 'SN-1', 1, 'in_stock')".into()
            )
            .await,
            "before the migration a returned serial is still held"
        );
        conn.close().await.unwrap();
    }

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    drop(store);

    let options = SqliteConnectOptions::from_str(&url(&path))
        .unwrap()
        .foreign_keys(true);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM serial_items")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(kept, 5, "no item is lost");
    let insert = |id: &str, serial: &str, status: &str| {
        format!(
            "INSERT INTO serial_items VALUES ('{id}', '00000000-0000-7000-8000-0000000000a1', '{serial}', 1, '{status}')"
        )
    };
    run(&mut conn, insert("n1", "SN-1", "in_stock"))
        .await
        .expect("the serial of a returned item is free");
    run(&mut conn, insert("n2", "SN-2", "in_stock"))
        .await
        .expect("the serial of a written-off item is free");
    run(&mut conn, insert("n5", "SN-5", "in_stock"))
        .await
        .expect("the serial of a cancelled item is still free");
    assert!(
        rejected(&mut conn, insert("n3", "SN-3", "in_stock")).await,
        "an item in stock holds its serial"
    );
    assert!(
        rejected(&mut conn, insert("n4", "SN-4", "in_stock")).await,
        "a sold item holds its serial"
    );
    assert!(
        rejected(&mut conn, insert("n6", "SN-1", "sold")).await,
        "the reused serial is live again"
    );
    run(&mut conn, insert("n7", "SN-2", "returned"))
        .await
        .expect("items that are not live never collide");
    let indexes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'serial_items_live'",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(indexes, 1);
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

/// The migrations before 0009, in order, to build databases from older versions.
const MIGRATIONS_THROUGH_8: [(&str, &str); 8] = [
    ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
    (
        "0002_buy_sell.sql",
        include_str!("../migrations/0002_buy_sell.sql"),
    ),
    (
        "0003_cancellations.sql",
        include_str!("../migrations/0003_cancellations.sql"),
    ),
    (
        "0004_serial_reuse.sql",
        include_str!("../migrations/0004_serial_reuse.sql"),
    ),
    (
        "0005_product_keys.sql",
        include_str!("../migrations/0005_product_keys.sql"),
    ),
    (
        "0006_serial_reuse_live.sql",
        include_str!("../migrations/0006_serial_reuse_live.sql"),
    ),
    (
        "0007_report_settings.sql",
        include_str!("../migrations/0007_report_settings.sql"),
    ),
    (
        "0008_report_reads.sql",
        include_str!("../migrations/0008_report_reads.sql"),
    ),
];

/// A database file at `path` with the first `through` migrations applied, and a connection to it.
async fn older_database(path: &Path, through: usize) -> SqliteConnection {
    let migrations = path.with_extension(format!("v{through}-migrations"));
    std::fs::create_dir_all(&migrations).unwrap();
    for (name, sql) in &MIGRATIONS_THROUGH_8[..through] {
        std::fs::write(migrations.join(name), sql).unwrap();
    }
    let migrator = Migrator::new(migrations.as_path()).await.unwrap();
    let options = SqliteConnectOptions::from_str(&url(path))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    migrator.run(&mut conn).await.unwrap();
    std::fs::remove_dir_all(&migrations).unwrap();
    conn
}

async fn v6_database(path: &Path, populated: bool) {
    let mut conn = older_database(path, 6).await;
    if populated {
        sqlx::raw_sql(
            "INSERT INTO settings (id, business_name, base_currency, closed_through, serial_threshold)
             VALUES (1, 'Old Acme', 'USD', '2026-06-30', 777);
             INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
             VALUES ('00000000-0000-7000-8000-0000000000b1', 'boss', 'Boss', 'hash', 'owner', 1,
                     '2023-01-01T00:00:00Z');",
        )
        .execute(&mut conn)
        .await
        .unwrap();
    }
    conn.close().await.unwrap();
}

async fn profile_rows(conn: &mut SqliteConnection) -> Vec<(i64, String, String, String)> {
    sqlx::query_as("SELECT id, brand_primary, brand_secondary, brand_accent FROM business_profile")
        .fetch_all(conn)
        .await
        .unwrap()
}

const DEFAULT_BRAND: (&str, &str, &str) = ("#1F2937", "#4B5563", "#1565C0");

#[tokio::test]
async fn migration_7_gives_a_populated_database_a_profile_and_default_report_settings() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v6_database(&path, true).await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    let settings = store.settings().await.unwrap();
    assert_eq!(settings.business_name, "Old Acme");
    assert_eq!(settings.serial_threshold, Some(777));
    assert_eq!(settings.fiscal_year_start_month, 1);
    assert_eq!(settings.isr.regime, gridflow_core::TaxRegime::None);
    assert_eq!(settings.isr.rate_bp, None);
    assert_eq!(settings.isr.basis, None);
    assert_eq!(settings.report_language, "es");
    drop(store);

    let mut conn = open_read_only(&path).await;
    assert_eq!(
        profile_rows(&mut conn).await,
        vec![(
            1,
            DEFAULT_BRAND.0.to_owned(),
            DEFAULT_BRAND.1.to_owned(),
            DEFAULT_BRAND.2.to_owned()
        )],
        "an existing installation gets its profile row"
    );
    let logos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM business_logo")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(logos, 0, "no logo until one is uploaded");
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn migration_7_leaves_an_empty_database_without_a_profile_until_initialize() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    v6_database(&path, false).await;

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    let mut conn = open_read_only(&path).await;
    assert!(profile_rows(&mut conn).await.is_empty());
    store
        .initialize(
            BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
            NewUser {
                username: "boss".to_owned(),
                display_name: "Boss".to_owned(),
                password_hash: "hash".to_owned(),
                role: Role::Owner,
            },
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(profile_rows(&mut conn).await.len(), 1);
    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn initialize_creates_the_profile_row_and_writes_the_report_settings() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    let mut settings = BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap());
    settings.fiscal_year_start_month = 7;
    settings.isr = gridflow_core::IsrConfig {
        regime: gridflow_core::TaxRegime::Custom,
        rate_bp: Some(1500),
        basis: Some(gridflow_core::IsrBasis::Income),
    };
    settings.report_language = "en".to_owned();
    store
        .initialize(
            settings.clone(),
            NewUser {
                username: "boss".to_owned(),
                display_name: "Boss".to_owned(),
                password_hash: "hash".to_owned(),
                role: Role::Owner,
            },
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(store.settings().await, Ok(settings));
    let mut conn = open_read_only(&path).await;
    assert_eq!(profile_rows(&mut conn).await.len(), 1);
    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn failed_initialize_leaves_no_profile_row() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    let owner = || NewUser {
        username: "boss".to_owned(),
        display_name: "Boss".to_owned(),
        password_hash: "hash".to_owned(),
        role: Role::Owner,
    };
    let settings = BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap());
    let duplicated = vec![
        gridflow_store::NewCategory {
            name: "Ventas".to_owned(),
            level: gridflow_core::CategoryLevel::Revenue,
        };
        2
    ];
    assert_eq!(
        store.initialize(settings, owner(), duplicated).await,
        Err(StoreError::Conflict("name_taken"))
    );
    let mut conn = open_read_only(&path).await;
    assert!(
        profile_rows(&mut conn).await.is_empty(),
        "the profile row is part of the same transaction"
    );
    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn report_settings_and_identity_tables_enforce_their_checks() {
    let dir = scratch_dir();
    let url = url(&dir.join("books.db"));
    let store = SqliteStore::connect(&url).await.unwrap();
    let mut conn = SqliteConnection::connect(&url).await.unwrap();

    run(
        &mut conn,
        "INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', 'MXN')".into(),
    )
    .await
    .unwrap();
    for set in [
        "fiscal_year_start_month = 0",
        "fiscal_year_start_month = 13",
        "tax_regime = 'resico'",
        "isr_rate_bp = 0",
        "isr_rate_bp = 10001",
        "isr_basis = 'revenue'",
        "report_language = 'fr'",
    ] {
        assert!(
            rejected(&mut conn, format!("UPDATE settings SET {set} WHERE id = 1")).await,
            "{set}"
        );
    }
    for set in [
        "fiscal_year_start_month = 12",
        "tax_regime = 'custom', isr_rate_bp = 10000, isr_basis = 'income'",
        "tax_regime = 'persona_moral_general', isr_rate_bp = 1, isr_basis = 'operating_profit'",
        "tax_regime = 'none', isr_rate_bp = NULL, isr_basis = NULL",
        "report_language = 'en'",
    ] {
        run(&mut conn, format!("UPDATE settings SET {set} WHERE id = 1"))
            .await
            .unwrap_or_else(|error| panic!("{set}: {error}"));
    }

    assert!(
        rejected(
            &mut conn,
            "INSERT INTO business_profile (id) VALUES (2)".into()
        )
        .await,
        "there is only one profile"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
             VALUES (2, 'image/png', x'00', x'00', 'now')"
                .into()
        )
        .await,
        "there is only one logo"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
             VALUES (1, 'image/gif', x'00', x'00', 'now')"
                .into()
        )
        .await,
        "only PNG, JPEG and SVG logos"
    );
    for media_type in ["image/png", "image/jpeg", "image/svg+xml"] {
        run(
            &mut conn,
            format!(
                "INSERT OR REPLACE INTO business_logo (id, media_type, bytes, sha256, updated_at)
                 VALUES (1, '{media_type}', x'00', x'00', 'now')"
            ),
        )
        .await
        .unwrap_or_else(|error| panic!("{media_type}: {error}"));
    }
    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn migration_11_gives_existing_settings_the_default_vat_rates() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    phase_1_database(&path, "MXN").await;
    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    assert_eq!(
        store.settings().await.map(|settings| settings.vat_rates_bp),
        Ok(vec![1600, 800, 0])
    );
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn malformed_stored_vat_rates_are_a_store_error() {
    let dir = scratch_dir();
    let url = url(&dir.join("books.db"));
    let store = SqliteStore::connect(&url).await.unwrap();
    store
        .initialize(
            BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
            NewUser {
                username: "boss".to_owned(),
                display_name: "Boss".to_owned(),
                password_hash: "hash".to_owned(),
                role: Role::Owner,
            },
            Vec::new(),
        )
        .await
        .unwrap();
    let mut conn = SqliteConnection::connect(&url).await.unwrap();
    for stored in ["", "16%", "1600,,0", "1600, 800", "-1"] {
        run(
            &mut conn,
            format!("UPDATE settings SET vat_rates_bp = '{stored}' WHERE id = 1"),
        )
        .await
        .unwrap();
        let read = store.settings().await;
        assert!(
            matches!(&read, Err(StoreError::Backend(message)) if message.contains("VAT rates")),
            "{stored:?}: {read:?}"
        );
        let update = store
            .update_settings(None, None, None, None, None, Some(vec![1600]))
            .await;
        assert!(
            matches!(update, Err(StoreError::Backend(_))),
            "{stored:?}: {update:?}"
        );
    }
    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

async fn run(conn: &mut SqliteConnection, sql: String) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&mut *conn)
        .await
        .map(|_| ())
}

async fn rejected(conn: &mut SqliteConnection, sql: String) -> bool {
    run(conn, sql).await.is_err()
}

#[tokio::test]
async fn phase_2_tables_enforce_their_checks() {
    let dir = scratch_dir();
    let url = url(&dir.join("books.db"));
    let store = SqliteStore::connect(&url).await.unwrap();
    let mut conn = SqliteConnection::connect(&url).await.unwrap();
    sqlx::raw_sql("PRAGMA foreign_keys = OFF")
        .execute(&mut conn)
        .await
        .unwrap();

    let category = |id: &str, active: i64| {
        format!(
            "INSERT INTO categories (id, name, level, active, created_at)
             VALUES ('{id}', '{id}', 'revenue', {active}, 'now')"
        )
    };
    assert!(rejected(&mut conn, category("c2", 2)).await, "flag is 0/1");
    run(&mut conn, category("c1", 1)).await.unwrap();

    let product = |id: &str, kind: &str, serial: i64| {
        format!(
            "INSERT INTO products (id, name, kind, serial_tracked, unit, active, created_at)
             VALUES ('{id}', '{id}', '{kind}', {serial}, 'pc', 1, 'now')"
        )
    };
    assert!(rejected(&mut conn, product("p2", "resale", 2)).await);
    assert!(rejected(&mut conn, product("p3", "service", 1)).await);
    run(&mut conn, product("p1", "resale", 1)).await.unwrap();

    sqlx::raw_sql(
        "INSERT INTO operations (id, kind, op_date, currency, memo, status, journal_entry_id,
                                 created_by, created_at)
         VALUES ('op1', 'opening', '2026-12-17', 'MXN', '', 'active', 'je1', 'u1', 'now')",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    let line = |no: i64, source: &str| {
        format!(
            "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind,
                                          tax, total, subtotal_base, tax_base,
                                          source_operation_id, source_line_no)
             VALUES ('op1', {no}, 'x', 1, 'exempt', 0, 1, 1, 0, {source})"
        )
    };
    run(&mut conn, line(1, "NULL, NULL")).await.unwrap();
    assert!(rejected(&mut conn, line(2, "'op1', NULL")).await);
    assert!(rejected(&mut conn, line(3, "NULL, 1")).await);
    run(&mut conn, line(4, "'op1', 1")).await.unwrap();

    let open_item = |id: &str, active: i64| {
        format!(
            "INSERT INTO open_items (id, operation_id, kind, currency, original, outstanding,
                                    outstanding_base, vat_pending_base, active)
             VALUES ('{id}', 'op1', 'receivable', 'MXN', 100, 100, 100, 0, {active})"
        )
    };
    assert!(rejected(&mut conn, open_item("oi3", 2)).await);
    for id in ["oi1", "oi2"] {
        run(&mut conn, open_item(id, 1)).await.unwrap();
    }
    let items: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM open_items WHERE operation_id = 'op1'")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(items, 2, "an opening holds several open items");

    conn.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

const BROKEN_SOURCE_PAIRS: [&str; 4] = [
    "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
     VALUES ('op1', NULL, NULL, 1)",
    "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
     VALUES ('op1', 'layer1', 'item1', 1)",
    "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind, tax,
     total, subtotal_base, tax_base, source_operation_id, source_line_no)
     VALUES ('op1', 0, 'x', 1, 'exempt', 0, 1, 1, 0, 'op0', NULL)",
    "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind, tax,
     total, subtotal_base, tax_base, source_operation_id, source_line_no)
     VALUES ('op1', 0, 'x', 1, 'exempt', 0, 1, 1, 0, NULL, 0)",
];

#[tokio::test]
async fn source_pair_checks_refuse_half_a_source() {
    let dir = scratch_dir();
    let url = url(&dir.join("books.db"));
    let store = SqliteStore::connect(&url).await.unwrap();
    let mut admin = SqliteConnection::connect(&url).await.unwrap();
    for sql in BROKEN_SOURCE_PAIRS {
        let error = sqlx::raw_sql(sql).execute(&mut admin).await.unwrap_err();
        assert!(
            error.to_string().contains("CHECK constraint failed"),
            "{sql}: {error}"
        );
    }
    admin.close().await.unwrap();
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn connect_existing_never_creates_the_file() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    assert_eq!(
        SqliteStore::connect_existing(&url(&path)).await.err(),
        Some(StoreError::NotFound)
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

    drop(SqliteStore::connect(&url(&path)).await.unwrap());
    let reopened = SqliteStore::connect_existing(&url(&path)).await.unwrap();
    assert_eq!(reopened.is_initialized().await, Ok(false));
    drop(reopened);
    std::fs::remove_dir_all(&dir).ok();
}

/// An operation of [`v7_adjustment_rows`]: its number, kind, journal lines as (system account
/// key, debit, credit) and number of operation lines.
type OldOperation = (u32, &'static str, &'static [(&'static str, i64, i64)], u32);

/// Inventory adjustments as a version 7 database holds them, before lines recorded their kind:
/// one per way the ledger can classify them, plus a sale. `true_` and `now` are the engine's
/// spellings of a true flag and of the current time.
fn v7_adjustment_rows(true_: &str, now: &str) -> String {
    let id = |prefix: &str, n: u32| format!("'00000000-0000-7000-8000-00000000{prefix}{n:03}'");
    let mut sql = format!(
        "INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', 'MXN');
         INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
         VALUES ({}, 'boss', 'Boss', 'hash', 'owner', {true_}, {now});",
        id("b", 1)
    );
    let operations: [OldOperation; 5] = [
        (
            1,
            "inventory_adjustment",
            &[("shrinkage", 100, 0), ("inventory", 0, 100)],
            2,
        ),
        (
            2,
            "inventory_adjustment",
            &[("other_expenses", 50, 0), ("inventory", 0, 50)],
            1,
        ),
        (
            3,
            "inventory_adjustment",
            &[("inventory", 70, 0), ("other_income", 0, 70)],
            1,
        ),
        (
            4,
            "inventory_adjustment",
            &[
                ("shrinkage", 10, 0),
                ("other_expenses", 20, 0),
                ("inventory", 0, 30),
            ],
            2,
        ),
        (
            5,
            "sale",
            &[("inventory", 90, 0), ("other_income", 0, 90)],
            1,
        ),
    ];
    for (n, kind, entry_lines, line_count) in operations {
        sql.push_str(&format!(
            "INSERT INTO journal_entries (id, entry_date, memo, created_at)
             VALUES ({}, '2027-01-10', 'old', {now});",
            id("e", n)
        ));
        for (line_no, (key, debit, credit)) in entry_lines.iter().enumerate() {
            sql.push_str(&format!(
                "INSERT INTO journal_lines (entry_id, line_no, account_kind, account_key, debit, credit)
                 VALUES ({}, {line_no}, 'system', '{key}', {debit}, {credit});",
                id("e", n)
            ));
        }
        sql.push_str(&format!(
            "INSERT INTO operations (id, kind, op_date, currency, memo, status, journal_entry_id,
                                     created_by, created_at)
             VALUES ({}, '{kind}', '2027-01-10', 'MXN', 'old', 'active', {}, {}, {now});",
            id("a", n),
            id("e", n),
            id("b", 1)
        ));
        for line_no in 0..line_count {
            sql.push_str(&format!(
                "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind,
                                              tax, total, subtotal_base, tax_base, cost_base)
                 VALUES ({}, {line_no}, 'old', 0, 'exempt', 0, 0, 0, 0, 0);",
                id("a", n)
            ));
        }
    }
    sql
}

/// The adjustment kinds migration 8 derives for [`v7_adjustment_rows`], per operation and line.
fn expected_backfill() -> Vec<(u128, Vec<Option<AdjustmentKind>>)> {
    let shrinkage = Some(AdjustmentKind::Shrinkage);
    let count = Some(AdjustmentKind::Count);
    vec![
        (1, vec![shrinkage, shrinkage]),
        (2, vec![count]),
        (3, vec![count]),
        (4, vec![None, None]),
        (5, vec![None]),
    ]
}

async fn backfilled_kinds(store: &impl Store) -> Vec<(u128, Vec<Option<AdjustmentKind>>)> {
    let mut found = Vec::new();
    for (n, _) in expected_backfill() {
        let id = Uuid::parse_str(&format!("00000000-0000-7000-8000-00000000a{n:03}"))
            .expect("a valid id");
        let detail = store.operation_detail(id).await.expect("operation_detail");
        found.push((
            n,
            detail
                .lines
                .iter()
                .map(|line| line.adjustment_kind)
                .collect(),
        ));
    }
    found
}

#[tokio::test]
async fn migration_8_backfills_adjustment_kind() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let mut conn = older_database(&path, 7).await;
    sqlx::raw_sql(AssertSqlSafe(v7_adjustment_rows(
        "1",
        "'2027-01-10T00:00:00Z'",
    )))
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    assert_eq!(backfilled_kinds(&store).await, expected_backfill());
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

/// Version 8 rows for migration 9: open items whose original base is still in their stored
/// values (an active sale with a live and a cancelled collection), and items of operations
/// cancelled later (a sale in dollars and an opening), whose outstanding values were zeroed.
fn v8_open_item_rows(true_: &str, false_: &str, now: &str) -> String {
    let id = |prefix: &str, n: u32| format!("'00000000-0000-7000-8000-00000000{prefix}{n:03}'");
    let mut sql = format!(
        "INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', 'MXN');
         INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
         VALUES ({}, 'boss', 'Boss', 'hash', 'owner', {true_}, {now});",
        id("b", 1)
    );
    const AR: &str = "accounts_receivable";
    let operations: [V8Operation; 8] = [
        (
            1,
            "sale",
            "2027-01-10",
            "MXN",
            "active",
            None,
            &[(AR, 11_600, 0), ("revenue", 0, 11_600)],
            &[(10_000, 1_600)],
        ),
        (
            2,
            "collection",
            "2027-01-20",
            "MXN",
            "active",
            None,
            &[("vat_output_collected", 3_000, 0), (AR, 0, 3_000)],
            &[],
        ),
        (
            3,
            "collection",
            "2027-01-25",
            "MXN",
            "cancelled",
            None,
            &[("vat_output_collected", 1_000, 0), (AR, 0, 1_000)],
            &[],
        ),
        (
            4,
            "cancellation",
            "2027-02-05",
            "MXN",
            "active",
            Some(3),
            &[(AR, 1_000, 0), ("vat_output_collected", 0, 1_000)],
            &[],
        ),
        (
            5,
            "sale",
            "2027-01-12",
            "USD",
            "cancelled",
            None,
            &[(AR, 12_180, 0), ("revenue", 0, 12_180)],
            &[(10_000, 1_600), (500, 80)],
        ),
        (
            6,
            "cancellation",
            "2027-02-10",
            "USD",
            "active",
            Some(5),
            &[("revenue", 12_180, 0), (AR, 0, 12_180)],
            &[],
        ),
        (
            7,
            "opening",
            "2027-01-01",
            "MXN",
            "cancelled",
            None,
            &[
                (AR, 7_000, 0),
                ("vat_input_pending", 160, 0),
                ("vat_output_pending", 0, 800),
                ("accounts_payable", 0, 1_000),
                ("opening_balance_equity", 0, 5_360),
            ],
            &[],
        ),
        (
            8,
            "cancellation",
            "2027-03-01",
            "MXN",
            "active",
            Some(7),
            &[
                ("vat_output_pending", 800, 0),
                ("accounts_payable", 1_000, 0),
                ("opening_balance_equity", 5_360, 0),
                (AR, 0, 7_000),
                ("vat_input_pending", 0, 160),
            ],
            &[],
        ),
    ];
    for (n, kind, on, currency, status, cancels, entry_lines, lines) in operations {
        sql.push_str(&format!(
            "INSERT INTO journal_entries (id, entry_date, memo, created_at)
             VALUES ({}, '{on}', 'old', {now});",
            id("e", n)
        ));
        for (line_no, (key, debit, credit)) in entry_lines.iter().enumerate() {
            sql.push_str(&format!(
                "INSERT INTO journal_lines (entry_id, line_no, account_kind, account_key, debit, credit)
                 VALUES ({}, {line_no}, 'system', '{key}', {debit}, {credit});",
                id("e", n)
            ));
        }
        let cancels = cancels.map_or("NULL".to_owned(), |of| id("a", of));
        sql.push_str(&format!(
            "INSERT INTO operations (id, kind, op_date, currency, memo, status, cancels_id,
                                     journal_entry_id, created_by, created_at)
             VALUES ({}, '{kind}', '{on}', '{currency}', 'old', '{status}', {cancels}, {}, {},
                     {now});",
            id("a", n),
            id("e", n),
            id("b", 1)
        ));
        for (line_no, (subtotal_base, tax_base)) in lines.iter().enumerate() {
            sql.push_str(&format!(
                "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind,
                                              tax, total, subtotal_base, tax_base, cost_base)
                 VALUES ({}, {line_no}, 'old', 0, 'exempt', 0, 0, {subtotal_base}, {tax_base}, 0);",
                id("a", n)
            ));
        }
    }
    let items: [V8Item; 5] = [
        (
            1,
            1,
            "receivable",
            "MXN",
            11_600,
            8_600,
            8_600,
            1_200,
            true_,
        ),
        (2, 5, "receivable", "USD", 600, 0, 0, 0, false_),
        (3, 7, "receivable", "MXN", 5_000, 0, 0, 0, false_),
        (4, 7, "receivable", "USD", 100, 0, 0, 0, false_),
        (5, 7, "payable", "USD", 50, 0, 0, 0, false_),
    ];
    for (n, operation, kind, currency, original, outstanding, base, vat, active) in items {
        sql.push_str(&format!(
            "INSERT INTO open_items (id, operation_id, kind, currency, original, outstanding,
                                     outstanding_base, vat_pending_base, active)
             VALUES ({}, {}, '{kind}', '{currency}', {original}, {outstanding}, {base}, {vat},
                     {active});",
            id("c", n),
            id("a", operation)
        ));
    }
    for (n, operation, amount, vat) in [(1, 2, 3_000, 400), (2, 3, 1_000, 100)] {
        sql.push_str(&format!(
            "INSERT INTO settlements (id, operation_id, open_item_id, amount, carrying_base,
                                      paid_base, vat_base)
             VALUES ({}, {}, {}, {amount}, {amount}, {amount}, {vat});",
            id("d", n),
            id("a", operation),
            id("c", 1)
        ));
    }
    sql
}

/// (item, operation, kind, currency, original, outstanding, base, VAT pending, active).
type V8Item<'a> = (u32, u32, &'a str, &'a str, i64, i64, i64, i64, &'a str);

/// (operation, kind, date, currency, status, cancelled operation, entry lines, line bases).
type V8Operation = (
    u32,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<u32>,
    &'static [(&'static str, i64, i64)],
    &'static [(i64, i64)],
);

/// What [`v8_open_item_rows`] shows on 2027-01-31 once migration 9 has backfilled the original
/// values: every item counts in full, so receivables and payables add up to the ledger. The VAT
/// of the two receivables of the cancelled opening cannot be split and stays 0.
async fn assert_backfilled_open_items(store: &impl Store) {
    use gridflow_store::{OpenItem, OpenItemAt, OpenItemKind};
    let id = |prefix: &str, n: u32| {
        Uuid::parse_str(&format!("00000000-0000-7000-8000-00000000{prefix}{n:03}")).unwrap()
    };
    let day = |month, day| NaiveDate::from_ymd_opt(2027, month, day).unwrap();
    let item = |n: u32,
                operation: u32,
                kind: OpenItemKind,
                currency: &str,
                original: i64,
                document_date: NaiveDate,
                (outstanding, base, vat): (i64, i64, i64)| OpenItemAt {
        item: OpenItem {
            id: id("c", n),
            operation_id: id("a", operation),
            kind,
            contact_id: None,
            currency: Currency::parse(currency).unwrap(),
            due_date: None,
            original,
            outstanding,
            outstanding_base: base,
            vat_pending_base: vat,
            active: true,
        },
        document_date,
        contact_name: None,
    };
    let receivable = OpenItemKind::Receivable;
    let on = day(1, 31);
    let mut reader = store.read_snapshot().await.unwrap();
    let receivables = reader.open_items_at(receivable, on).await.unwrap();
    let payables = reader
        .open_items_at(OpenItemKind::Payable, on)
        .await
        .unwrap();
    let ar = reader
        .account_balance(&AccountRef::System(SystemAccount::AccountsReceivable), on)
        .await
        .unwrap();
    let ap = reader
        .account_balance(&AccountRef::System(SystemAccount::AccountsPayable), on)
        .await
        .unwrap();
    drop(reader);
    assert_eq!(
        receivables,
        vec![
            item(
                1,
                1,
                receivable,
                "MXN",
                11_600,
                day(1, 10),
                (7_600, 7_600, 1_100)
            ),
            item(
                2,
                5,
                receivable,
                "USD",
                600,
                day(1, 12),
                (600, 12_180, 1_680)
            ),
            item(3, 7, receivable, "MXN", 5_000, day(1, 1), (5_000, 5_000, 0)),
            item(4, 7, receivable, "USD", 100, day(1, 1), (100, 2_000, 0)),
        ]
    );
    assert_eq!(
        payables,
        vec![item(
            5,
            7,
            OpenItemKind::Payable,
            "USD",
            50,
            day(1, 1),
            (50, 1_000, 160)
        )]
    );
    assert_eq!(
        receivables
            .iter()
            .map(|row| row.item.outstanding_base)
            .sum::<i64>(),
        ar
    );
    assert_eq!(
        payables
            .iter()
            .map(|row| row.item.outstanding_base)
            .sum::<i64>(),
        -ap
    );
}

#[tokio::test]
async fn migration_9_backfills_open_item_original_base() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let mut conn = older_database(&path, 8).await;
    sqlx::raw_sql(AssertSqlSafe(v8_open_item_rows(
        "1",
        "0",
        "'2027-01-10T00:00:00Z'",
    )))
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    assert_backfilled_open_items(&store).await;
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
}

const LAYER_LOOKUPS: [&str; 3] = [
    "SELECT SUM(quantity) FROM inventory_consumptions WHERE layer_id = '00000000-0000-7000-8000-000000000001'",
    "SELECT SUM(amount) FROM cost_adjustments WHERE layer_id = '00000000-0000-7000-8000-000000000001'",
    "SELECT SUM(amount) FROM cost_adjustments WHERE serial_item_id = '00000000-0000-7000-8000-000000000001'",
];

#[tokio::test]
async fn migration_10_lets_stock_lookups_by_layer_and_serial_item_use_an_index() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    drop(store);
    let mut conn = open_read_only(&path).await;
    for lookup in LAYER_LOOKUPS {
        let plan: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(AssertSqlSafe(format!("EXPLAIN QUERY PLAN {lookup}")))
                .fetch_all(&mut conn)
                .await
                .unwrap();
        assert!(
            plan.iter()
                .all(|(_, _, _, detail)| detail.starts_with("SEARCH") && detail.contains("INDEX")),
            "{lookup}: {plan:?}"
        );
    }
    conn.close().await.unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn open_file_takes_a_path_with_spaces_and_accents() {
    let dir = scratch_dir().join("Mis Documentos Contabilidad Año");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("libro de cuentas ñandú.db");

    let store = SqliteStore::open_file(&path).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(LATEST_SCHEMA_VERSION));
    store.close().await;
    assert!(path.is_file());

    let reopened = SqliteStore::open_file(&path).await.unwrap();
    assert_eq!(reopened.is_initialized().await, Ok(false));
    reopened.close().await;
    std::fs::remove_dir_all(dir.parent().unwrap()).ok();
}

#[tokio::test]
async fn close_releases_the_database_file() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let store = SqliteStore::open_file(&path).await.unwrap();
    assert_eq!(store.is_initialized().await, Ok(false));

    store.close().await;
    let moved = dir.join("moved.db");
    std::fs::rename(&path, &moved).unwrap();
    assert!(moved.is_file());
    std::fs::remove_dir_all(&dir).ok();
}

async fn newer_database(path: &Path) -> Vec<u8> {
    SqliteStore::open_file(path).await.unwrap().close().await;
    let options = SqliteConnectOptions::new().filename(path);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (99, 'from the future', 1, x'00', 0)",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    std::fs::read(path).unwrap()
}

#[tokio::test]
async fn a_database_from_a_newer_gridflow_is_refused_untouched() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    let before = newer_database(&path).await;

    assert_eq!(
        SqliteStore::open_file(&path).await.err(),
        Some(StoreError::Conflict("database_too_new"))
    );
    assert_eq!(
        SqliteStore::connect(&url(&path)).await.err(),
        Some(StoreError::Conflict("database_too_new"))
    );
    assert_eq!(
        SqliteStore::connect_existing(&url(&path)).await.err(),
        Some(StoreError::Conflict("database_too_new"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(backups_in(&dir).is_empty());
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["books.db".to_owned()]);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_rollback_mode_database_from_a_newer_gridflow_is_refused_untouched() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    newer_database(&path).await;
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .journal_mode(SqliteJournalMode::Delete);
    SqliteConnection::connect_with(&options)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(&before[18..20], &[1, 1]);

    assert_eq!(
        SqliteStore::open_file(&path).await.err(),
        Some(StoreError::Conflict("database_too_new"))
    );
    assert_eq!(
        SqliteStore::connect(&url(&path)).await.err(),
        Some(StoreError::Conflict("database_too_new"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["books.db".to_owned()]);
    std::fs::remove_dir_all(&dir).ok();
}

async fn schema_database(path: &Path, dump: &'static str) {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(false);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::raw_sql(dump).execute(&mut conn).await.unwrap();
    conn.close().await.unwrap();
}

async fn schema_11_database(path: &Path) {
    schema_database(path, include_str!("fixtures/schema_11.sql")).await;
}

type SchemaEntry = (String, String, String, Option<String>);

async fn schema_entries(conn: &mut SqliteConnection) -> Vec<SchemaEntry> {
    sqlx::query_as("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .fetch_all(conn)
        .await
        .unwrap()
}

type StoredTable = (String, Vec<String>, Vec<String>);

async fn stored_tables(conn: &mut SqliteConnection) -> Vec<StoredTable> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name <> '_sqlx_migrations'
         ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    let mut tables = Vec::new();
    for name in names {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                .bind(&name)
                .fetch_all(&mut *conn)
                .await
                .unwrap();
        let rows = stored_rows(conn, &name, &columns).await;
        tables.push((name, columns, rows));
    }
    tables
}

async fn stored_rows(conn: &mut SqliteConnection, table: &str, columns: &[String]) -> Vec<String> {
    let cells: Vec<String> = columns
        .iter()
        .map(|column| format!("quote({column})"))
        .collect();
    sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT {} FROM {table} ORDER BY rowid",
        cells.join(" || ',' || ")
    )))
    .fetch_all(conn)
    .await
    .unwrap()
}

async fn assert_sound(conn: &mut SqliteConnection) {
    let dangling = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&mut *conn)
        .await
        .unwrap();
    assert!(dangling.is_empty());
    let integrity: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(conn)
        .await
        .unwrap();
    assert_eq!(integrity, ["ok"]);
}

async fn vary_schema_11_rows(path: &Path) {
    let mut conn = SqliteConnection::connect(&url(path)).await.unwrap();
    run(
        &mut conn,
        "UPDATE operations SET memo = 'memo ' || rowid;
         UPDATE operations SET rowid = 1000 WHERE rowid = 1;
         INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, last_seen_at,
                               user_agent)
         SELECT '00000000-0000-7000-8000-00000000fa4e', id,
                CAST('fake-token-hash-for-upgrade-test' AS BLOB), '2026-12-22T00:00:00.000000Z',
                '2099-01-01T00:00:00.000000Z', '2026-12-22T00:00:00.000000Z', 'fake agent'
         FROM users;"
            .to_owned(),
    )
    .await
    .unwrap();
    let by_rowid: Vec<(String, String)> =
        sqlx::query_as("SELECT id, memo FROM operations ORDER BY rowid")
            .fetch_all(&mut conn)
            .await
            .unwrap();
    assert!(!by_rowid.is_sorted());
    let memos: HashSet<&String> = by_rowid.iter().map(|(_, memo)| memo).collect();
    assert_eq!(memos.len(), by_rowid.len());
    conn.close().await.unwrap();
}

#[tokio::test]
async fn upgrade_from_11_keeps_every_row() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    schema_11_database(&path).await;
    vary_schema_11_rows(&path).await;
    let mut conn = open_read_only(&path).await;
    let tables = stored_tables(&mut conn).await;
    let schema = schema_entries(&mut conn).await;
    conn.close().await.unwrap();
    let operations = tables.iter().find(|table| table.0 == "operations").unwrap();
    assert_eq!(operations.2.len(), 19);
    let sessions = tables.iter().find(|table| table.0 == "sessions").unwrap();
    assert_eq!(sessions.2.len(), 1);

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    store.close().await;

    let mut conn = open_read_only(&path).await;
    for (table, columns, rows) in &tables {
        assert_eq!(
            &stored_rows(&mut conn, table, columns).await,
            rows,
            "{table}"
        );
    }
    assert_sound(&mut conn).await;
    let upgraded = schema_entries(&mut conn).await;
    conn.close().await.unwrap();
    let (kept, added): (Vec<SchemaEntry>, Vec<SchemaEntry>) = upgraded
        .into_iter()
        .partition(|entry| schema.iter().any(|old| old.1 == entry.1));
    assert_eq!(
        added
            .iter()
            .filter(|entry| entry.3.is_some())
            .map(|entry| entry.1.as_str())
            .collect::<Vec<_>>(),
        ["idempotency_keys", "recipe_lines", "recipes"]
    );
    let expected: Vec<SchemaEntry> = schema
        .into_iter()
        .map(|(kind, name, table, sql)| {
            let sql = sql.map(|sql| match name.as_str() {
                "operations" => sql.replace("'cancellation')", "'cancellation', 'production', 'cost_correction')"),
                "cost_adjustments" => sql.replace("amount > 0", "amount <> 0"),
                "operation_lines" => sql.replace(
                    ",\n    PRIMARY KEY",
                    ", production_role TEXT\n    CHECK (production_role IN ('input', 'output')),\n    PRIMARY KEY",
                ),
                _ => sql,
            });
            (kind, name, table, sql)
        })
        .collect();
    assert_eq!(kept, expected);

    let backups = backups_in(&dir);
    assert_eq!(backups.len(), 1);
    let mut backup = open_read_only(&backups[0]).await;
    assert_eq!(stored_tables(&mut backup).await, tables);
    backup.close().await.unwrap();
    let restored = SqliteStore::connect_existing(&url(&backups[0]))
        .await
        .unwrap();
    assert_eq!(restored.schema_version().await, Ok(13));
    restored.close().await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_failed_upgrade_from_11_changes_nothing_and_can_be_retried() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    schema_11_database(&path).await;
    let mut conn = SqliteConnection::connect(&url(&path)).await.unwrap();
    run(&mut conn, "CREATE TABLE recipe_lines (blocker)".to_owned())
        .await
        .unwrap();
    let tables = stored_tables(&mut conn).await;
    let schema = schema_entries(&mut conn).await;
    conn.close().await.unwrap();

    assert!(matches!(
        SqliteStore::connect(&url(&path)).await.err(),
        Some(StoreError::Backend(_))
    ));

    let mut conn = SqliteConnection::connect(&url(&path)).await.unwrap();
    assert_eq!(stored_tables(&mut conn).await, tables);
    assert_eq!(schema_entries(&mut conn).await, schema);
    let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(version, 11);
    assert_sound(&mut conn).await;
    let backups = backups_in(&dir);
    assert_eq!(backups.len(), 1);
    std::fs::remove_file(&backups[0]).unwrap();
    run(&mut conn, "DROP TABLE recipe_lines".to_owned())
        .await
        .unwrap();
    conn.close().await.unwrap();

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    store.close().await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_failed_upgrade_from_12_changes_nothing_and_can_be_retried() {
    let dir = scratch_dir();
    let path = dir.join("books.db");
    schema_database(&path, include_str!("fixtures/schema_12.sql")).await;
    let mut conn = SqliteConnection::connect(&url(&path)).await.unwrap();
    run(
        &mut conn,
        "CREATE TABLE idempotency_keys (blocker)".to_owned(),
    )
    .await
    .unwrap();
    let tables = stored_tables(&mut conn).await;
    let schema = schema_entries(&mut conn).await;
    conn.close().await.unwrap();

    assert!(matches!(
        SqliteStore::connect(&url(&path)).await.err(),
        Some(StoreError::Backend(_))
    ));

    let mut conn = SqliteConnection::connect(&url(&path)).await.unwrap();
    assert_eq!(stored_tables(&mut conn).await, tables);
    assert_eq!(schema_entries(&mut conn).await, schema);
    assert_sound(&mut conn).await;
    let backups = backups_in(&dir);
    assert_eq!(backups.len(), 1);
    std::fs::remove_file(&backups[0]).unwrap();
    run(&mut conn, "DROP TABLE idempotency_keys".to_owned())
        .await
        .unwrap();
    conn.close().await.unwrap();

    let store = SqliteStore::connect(&url(&path)).await.unwrap();
    assert_eq!(store.schema_version().await, Ok(13));
    store.close().await;
    std::fs::remove_dir_all(&dir).ok();
}
