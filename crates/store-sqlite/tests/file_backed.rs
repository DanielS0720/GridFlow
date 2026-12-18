use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{NaiveDate, TimeDelta, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{BusinessSettings, NewUser, Role, Store, StoreError};
use gridflow_store_sqlite::SqliteStore;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{AssertSqlSafe, Connection, SqliteConnection};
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
    assert_eq!(second.schema_version().await, Ok(4));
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

    assert_eq!(store.schema_version().await, Ok(4));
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
    assert_eq!(second.schema_version().await, Ok(4));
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
             VALUES ('p', 'Phone', 'resale', 1, 'pza', 1, '2023-01-01T00:00:00Z');
         INSERT INTO operations (id, kind, op_date, currency, memo, status, journal_entry_id,
                                 created_by, created_at)
             VALUES ('o', 'purchase', '2023-01-01', 'MXN', '', 'cancelled', 'j', 'u',
                     '2023-01-01T00:00:00Z');
         INSERT INTO serial_items VALUES ('s1', 'p', 'SN-1', 100, 'cancelled');
         INSERT INTO serial_items VALUES ('s2', 'p', 'SN-2', 200, 'in_stock');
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
    assert_eq!(store.schema_version().await, Ok(4));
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
            "p".to_owned(),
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
        "INSERT INTO serial_items VALUES ('s3', 'p', 'SN-1', 300, 'in_stock')".into(),
    )
    .await
    .expect("the serial of a cancelled item is free");
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO serial_items VALUES ('s4', 'p', 'SN-2', 400, 'in_stock')".into()
        )
        .await,
        "a live serial stays unique"
    );
    assert!(
        rejected(
            &mut conn,
            "INSERT INTO serial_items VALUES ('s5', 'p', 'SN-1', 500, 'sold')".into()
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
