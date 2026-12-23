mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use common::bakery::{add, input};
use common::scenario::quarter_scenario;
use common::{
    PgDatabase, TestApp, cancelled, created, get, pg_admin_url, spawn_app_at,
    spawn_postgres_app_on, spawn_sqlite_app_on,
};
use gridflow_api::migrate::{BACKUP_INFIX, MigrateError, MigrationSummary, sqlite_to_postgres};
use gridflow_store::Store;
use gridflow_store::transfer::TABLES;
use gridflow_store_postgres::PgStore;
use gridflow_store_postgres::transfer::{TargetState, probe};
use gridflow_store_sqlite::SqliteStore;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, Connection, PgConnection, SqliteConnection, SqlitePool};
use tempfile::TempDir;
use url::Url;
use uuid::Uuid;

const REPORTS: [&str; 9] = [
    "income-statement",
    "expenses",
    "sales",
    "vat",
    "inventory",
    "receivables",
    "payables",
    "money-accounts",
    "fixed-assets",
];

const QUERIES: [&str; 5] = [
    "period=quarter&year=2027&quarter=1",
    "period=month&year=2027&month=1",
    "period=month&year=2027&month=3",
    "period=year&year=2027&compare=none&lang=es",
    "period=year&year=2026&lang=en",
];

const RECIPE: &str = "
    INSERT INTO recipes (product_id, yield_qty, notes, updated_at, updated_by)
    SELECT p.id, 2000, 'Two at a time', '2027-01-05T10:00:00.000000Z', u.id
    FROM products p, users u WHERE p.name = 'Laptop';
    INSERT INTO recipe_lines (product_id, line_no, input_product_id, quantity, unit)
    SELECT r.product_id, 0, p.id, 1500, 'm' FROM recipes r, products p WHERE p.name = 'Cable';
";

const CORRECTION: &str = "
    INSERT INTO journal_entries (id, entry_date, memo, reverses_id, created_at)
    VALUES ('00000000-0000-7000-8000-00000000c0e1', '2027-04-10', 'Cost of the cable', NULL,
            '2027-04-10T10:00:00.000000Z');
    INSERT INTO journal_lines (entry_id, line_no, account_kind, account_key, debit, credit)
    VALUES ('00000000-0000-7000-8000-00000000c0e1', 0, 'system', 'inventory', 700, 0),
           ('00000000-0000-7000-8000-00000000c0e1', 1, 'system', 'opening_balance_equity', 0, 700);
    INSERT INTO operations (id, kind, op_date, currency, memo, status, related_id,
                            journal_entry_id, created_by, created_at)
    SELECT '00000000-0000-7000-8000-00000000c0e2', 'cost_correction', '2027-04-10', o.currency,
           'Cost of the cable', 'active', o.id, '00000000-0000-7000-8000-00000000c0e1',
           o.created_by, '2027-04-10T10:00:00.000000Z'
    FROM operations o WHERE o.kind = 'opening';
    INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
    SELECT '00000000-0000-7000-8000-00000000c0e2', MIN(l.id), NULL, -700
    FROM inventory_layers l JOIN products p ON p.id = l.product_id
    WHERE p.name = 'Cable' AND l.active = 1 AND l.qty_remaining > 0;
    UPDATE inventory_layers SET cost_in = cost_in + 700, cost_remaining = cost_remaining + 700
    WHERE id IN (SELECT layer_id FROM cost_adjustments WHERE amount < 0);
    INSERT INTO idempotency_keys (key, user_id, request_hash, operation_id, warnings)
    SELECT '00000000-0000-4000-8000-00000000c0e3', created_by, randomblob(32), id, '[]'
    FROM operations WHERE kind = 'cost_correction';
";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

async fn migrate(path: &Path, url: &str) -> Result<MigrationSummary, MigrateError> {
    sqlite_to_postgres(path, url, &|_| {}).await
}

async fn business() -> TestApp {
    let app = spawn_app_at(today()).await;
    app.owner_token().await;
    app
}

async fn production_scenario(app: &TestApp, token: &str) {
    let flour = add(app, token, "Harina", "raw_material", "kg").await;
    let cake = add(app, token, "Pastel", "finished_good", "pza").await;
    let bought = json!({
        "date": "2027-02-01", "currency": "MXN", "payment": { "type": "credit" },
        "lines": [{ "product_id": flour, "quantity": "10", "unit_price": 1_800, "tax": "exempt" }],
    });
    created(app, "/purchases", token, "operation", &bought).await;
    let order = |date: &str, quantity: &str| {
        json!({
            "date": date, "product_id": cake, "quantity": quantity,
            "inputs": [input(&flour, "500", "g")],
        })
    };
    let kept = order("2027-02-05", "3");
    created(app, "/production-orders", token, "operation", &kept).await;
    let undone = order("2027-03-01", "2");
    let undone = created(app, "/production-orders", token, "operation", &undone).await;
    cancelled(app, token, &undone, "2027-03-31").await;
}

async fn read_only_pool(path: &Path) -> SqlitePool {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap()
}

async fn sqlite_count(pool: &SqlitePool, table: &str) -> u64 {
    let count: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .unwrap();
    count as u64
}

async fn sqlite_execute(path: &Path, sql: &'static str) {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(false);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    conn.close().await.unwrap();
}

async fn pg_scalar(url: &str, sql: &str) -> i64 {
    let mut conn = PgConnection::connect(url).await.unwrap();
    let value: i64 = sqlx::query_scalar(AssertSqlSafe(sql.to_owned()))
        .fetch_one(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    value
}

async fn pg_execute(url: &str, sql: String) {
    let mut conn = PgConnection::connect(url).await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

fn backups(path: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|candidate| {
            candidate
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(BACKUP_INFIX)
        })
        .collect()
}

fn sha256(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path)
        .ok()
        .map(|bytes| Sha256::digest(bytes).to_vec())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

struct RoleGuard {
    admin_url: String,
    role: String,
    database: Option<PgDatabase>,
}

impl Drop for RoleGuard {
    fn drop(&mut self) {
        drop(self.database.take());
        let admin_url = self.admin_url.clone();
        let role = self.role.clone();
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let mut admin = PgConnection::connect(&admin_url).await?;
                sqlx::raw_sql(AssertSqlSafe(format!("DROP ROLE IF EXISTS {role}")))
                    .execute(&mut admin)
                    .await?;
                admin.close().await
            })
        })
        .join();
        if !matches!(dropped, Ok(Ok(()))) {
            eprintln!("could not drop the test role {}", self.role);
        }
    }
}

#[tokio::test]
async fn migrated_reports_are_identical() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    quarter_scenario(&app, &token).await;
    production_scenario(&app, &token).await;
    let path = app.sqlite_path();
    sqlite_execute(&path, RECIPE).await;
    sqlite_execute(&path, CORRECTION).await;
    let (database, url) = PgDatabase::create(&admin_url).await;

    let started = Instant::now();
    let summary = migrate(&path, &url).await.unwrap();
    println!("sqlite to postgres: {} ms", started.elapsed().as_millis());

    let pool = read_only_pool(&path).await;
    let mut expected = Vec::new();
    for table in TABLES {
        expected.push(((*table).to_owned(), sqlite_count(&pool, table).await));
    }
    assert_eq!(summary.tables, expected);
    assert!(
        summary.tables.iter().all(|(_, rows)| *rows > 0),
        "{summary}"
    );
    assert_eq!(
        summary.sessions_skipped,
        sqlite_count(&pool, "sessions").await
    );
    assert!(summary.sessions_skipped > 0);
    assert_eq!(summary.schema_version, 13);
    assert_eq!(summary.years_checked, [2026, 2027]);
    assert_eq!(summary.source, path);
    assert!(summary.source_backup.is_file());
    pool.close().await;
    for (table, rows) in &summary.tables {
        let copied = pg_scalar(&url, &format!("SELECT COUNT(*) FROM {table}")).await;
        assert_eq!(copied as u64, *rows, "{table}");
    }
    assert_eq!(pg_scalar(&url, "SELECT COUNT(*) FROM sessions").await, 0);
    let orders = "SELECT COUNT(*) FROM operations WHERE kind = 'production' AND status =";
    for status in ["active", "cancelled"] {
        let copied = pg_scalar(&url, &format!("{orders} '{status}'")).await;
        assert_eq!(copied, 1, "{status}");
    }

    let correction = "SELECT SUM(a.amount)::bigint FROM cost_adjustments a
        JOIN operations o ON o.id = a.operation_id WHERE o.kind = 'cost_correction'";
    assert_eq!(pg_scalar(&url, correction).await, -700);
    let key = "SELECT SUM(octet_length(request_hash))::bigint FROM idempotency_keys
        WHERE key = '00000000-0000-4000-8000-00000000c0e3' AND warnings = '[]'";
    assert_eq!(pg_scalar(&url, key).await, 32);

    let server = spawn_postgres_app_on(database, url, today()).await;
    let server_token = server.owner_token().await;
    for report in REPORTS {
        for query in QUERIES {
            let path = format!("/reports/{report}?{query}");
            let (status, local) = get(&app, &path, &token).await;
            assert_eq!(status, 200, "{path}: {local}");
            let (status, moved) = get(&server, &path, &server_token).await;
            assert_eq!(status, 200, "{path}: {moved}");
            assert_eq!(moved, local, "{path}");
        }
    }
    let (status, logo) = get(&server, "/business-profile", &server_token).await;
    assert_eq!(status, 200);
    assert_eq!(logo["has_logo"], true, "{logo}");
}

#[tokio::test]
async fn upgraded_schema_11_reports_are_identical() {
    let dir = TempDir::new().unwrap();
    sqlite_execute(
        &dir.path().join("test.db"),
        include_str!("../../store-sqlite/tests/fixtures/schema_11.sql"),
    )
    .await;
    let before: Value = serde_json::from_str(include_str!(
        "../../store-sqlite/tests/fixtures/schema_11_reports.json"
    ))
    .unwrap();
    let app = spawn_sqlite_app_on(dir, today()).await;
    let token = app.owner_token().await;
    assert_eq!(app.store().schema_version().await.unwrap(), 13);
    for report in REPORTS {
        let path = format!("/reports/{report}?period=year&year=2027");
        let (status, after) = get(&app, &path, &token).await;
        assert_eq!(status, 200, "{path}: {after}");
        assert_eq!(after, before[report], "{path}");
    }
}

async fn stored_rows(path: &Path) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let pool = read_only_pool(path).await;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table'
         AND name NOT IN ('_sqlx_migrations', 'sessions', 'idempotency_keys')",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut stored = BTreeMap::new();
    for table in tables {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                .bind(&table)
                .fetch_all(&pool)
                .await
                .unwrap();
        let cells: Vec<String> = columns
            .iter()
            .map(|column| format!("quote({column})"))
            .collect();
        let rows: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT {} FROM {table} ORDER BY rowid",
            cells.join(" || ',' || ")
        )))
        .fetch_all(&pool)
        .await
        .unwrap();
        stored.insert(table, (columns, rows));
    }
    pool.close().await;
    stored
}

#[tokio::test]
async fn upgrade_from_schema_12_keeps_every_row_and_report() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("test.db");
    sqlite_execute(
        &path,
        include_str!("../../store-sqlite/tests/fixtures/schema_12.sql"),
    )
    .await;
    sqlite_execute(
        &path,
        "UPDATE operations SET rowid = 1000 WHERE rowid = 1;
         UPDATE cost_adjustments SET rowid = 1000 WHERE rowid = 1;",
    )
    .await;
    let before = stored_rows(&path).await;
    assert_eq!(before["operations"].1.len(), 25);
    assert_eq!(before["cost_adjustments"].1.len(), 2);

    let app = spawn_sqlite_app_on(dir, today()).await;

    assert_eq!(app.store().schema_version().await.unwrap(), 13);
    assert_eq!(stored_rows(&path).await, before);
    let pool = read_only_pool(&path).await;
    let dangling = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(dangling.is_empty());
    pool.close().await;
    let token = app.owner_token().await;
    let mut reports = Map::new();
    for report in REPORTS {
        let path = format!("/reports/{report}?period=year&year=2027");
        let (status, body) = get(&app, &path, &token).await;
        assert_eq!(status, 200, "{path}: {body}");
        reports.insert(report.to_owned(), body);
    }
    assert_eq!(
        serde_json::to_string_pretty(&Value::Object(reports)).unwrap() + "\n",
        include_str!("../../store-sqlite/tests/fixtures/schema_12_reports.json")
    );
}

#[tokio::test]
async fn source_file_is_untouched() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let app = business().await;
    let path = app.sqlite_path();
    let wal = sidecar(&path, "-wal");
    let file_before = sha256(&path).unwrap();
    let wal_before = sha256(&wal);
    let (_database, url) = PgDatabase::create(&admin_url).await;

    let summary = migrate(&path, &url).await.unwrap();

    assert_eq!(sha256(&path).unwrap(), file_before);
    if wal_before.is_some() {
        assert_eq!(sha256(&wal), wal_before);
    } else if let Ok(bytes) = std::fs::read(&wal) {
        assert!(bytes.is_empty());
    }
    assert_eq!(backups(&path), std::slice::from_ref(&summary.source_backup));
    let name = summary.source_backup.file_name().unwrap().to_string_lossy();
    assert!(
        name.starts_with("test.db.backup-before-postgres-"),
        "{name}"
    );
    assert!(name.ends_with(".db"), "{name}");
    let backup = SqliteStore::open_read_only(&summary.source_backup)
        .await
        .unwrap();
    assert!(backup.is_initialized().await.unwrap());
    assert_eq!(backup.schema_version().await.unwrap(), 13);
}

#[tokio::test]
async fn target_not_empty_is_refused() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let source = business().await;
    let path = source.sqlite_path();
    let (database, url) = PgDatabase::create(&admin_url).await;
    let target = spawn_postgres_app_on(database, url.clone(), today()).await;
    target.owner_token().await;
    let users = pg_scalar(&url, "SELECT COUNT(*) FROM users").await;
    let sessions = pg_scalar(&url, "SELECT COUNT(*) FROM sessions").await;
    let migrations = pg_scalar(
        &url,
        "SELECT COUNT(*) * 1000 + MAX(version) FROM _sqlx_migrations",
    )
    .await;
    assert_eq!(users, 1);

    assert_eq!(
        migrate(&path, &url).await,
        Err(MigrateError::TargetNotEmpty)
    );

    assert_eq!(pg_scalar(&url, "SELECT COUNT(*) FROM users").await, users);
    assert_eq!(
        pg_scalar(&url, "SELECT COUNT(*) FROM sessions").await,
        sessions
    );
    assert_eq!(
        pg_scalar(
            &url,
            "SELECT COUNT(*) * 1000 + MAX(version) FROM _sqlx_migrations"
        )
        .await,
        migrations
    );
    assert_eq!(probe(&url).await.unwrap(), TargetState::NotEmpty);
    assert!(backups(&path).is_empty());
}

#[tokio::test]
async fn move_fails_fast_when_the_target_is_locked() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let source = business().await;
    let path = source.sqlite_path();
    let cases = ["ACCESS EXCLUSIVE", "ROW EXCLUSIVE"].map(|mode| {
        let (admin_url, path) = (&admin_url, &path);
        async move {
            let (_database, url) = PgDatabase::create(admin_url).await;
            PgStore::connect(&url).await.unwrap().close().await;
            let mut other = PgConnection::connect(&url).await.unwrap();
            let lock = format!("BEGIN; LOCK TABLE settings IN {mode} MODE");
            sqlx::raw_sql(AssertSqlSafe(lock))
                .execute(&mut other)
                .await
                .unwrap();

            let started = Instant::now();
            let moved = migrate(path, &url);
            let moved = tokio::time::timeout(Duration::from_secs(20), moved).await;
            let error = moved.unwrap().unwrap_err();

            let elapsed = started.elapsed();
            assert_eq!(error.code(), "target_in_use", "{mode}: {error}");
            assert!(error.to_string().contains("another program"), "{error}");
            assert!(elapsed >= Duration::from_secs(9), "{mode}: {elapsed:?}");
            other.close().await.unwrap();
            assert_eq!(probe(&url).await.unwrap(), TargetState::EmptyGridFlow);
        }
    });
    futures::future::join_all(cases).await;
}

#[tokio::test]
async fn outdated_source_is_refused() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("old.db");
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../store-sqlite/migrations");
    Migrator::new(migrations)
        .await
        .unwrap()
        .run_to(12, &pool)
        .await
        .unwrap();
    pool.close().await;
    let before = sha256(&path).unwrap();
    let url = pg_admin_url().unwrap_or_else(|| "postgres://u:p@127.0.0.1:1/none".to_owned());

    assert_eq!(
        migrate(&path, &url).await,
        Err(MigrateError::SourceSchema {
            found: 12,
            expected: 13
        })
    );

    assert_eq!(sha256(&path).unwrap(), before);
    assert!(backups(&path).is_empty());
}

#[tokio::test]
async fn inexact_value_rolls_back() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let app = business().await;
    let path = app.sqlite_path();
    let options = SqliteConnectOptions::new().filename(&path);
    let mut raw = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::query("UPDATE settings SET serial_threshold = '12a'")
        .execute(&mut raw)
        .await
        .unwrap();
    raw.close().await.unwrap();
    let (_database, url) = PgDatabase::create(&admin_url).await;

    let outcome = migrate(&path, &url).await;

    let Err(MigrateError::Inexact(message)) = &outcome else {
        panic!("{outcome:?}");
    };
    assert!(message.contains("settings.serial_threshold"), "{message}");
    assert!(message.contains("\"12a\""), "{message}");
    assert_eq!(probe(&url).await.unwrap(), TargetState::EmptyGridFlow);
    assert_eq!(pg_scalar(&url, "SELECT COUNT(*) FROM users").await, 0);
}

#[tokio::test]
async fn not_postgres_is_refused() {
    let app = business().await;
    let path = app.sqlite_path();
    for url in [
        "sqlite://other.db",
        "mysql://u:p@127.0.0.1/gridflow",
        "",
        "other.db",
    ] {
        assert_eq!(
            migrate(&path, url).await,
            Err(MigrateError::NotPostgres),
            "{url}"
        );
    }
    let missing = path.with_file_name("missing.db");
    assert_eq!(
        migrate(&missing, "postgres://u:p@127.0.0.1:1/none").await,
        Err(MigrateError::SourceMissing)
    );
    assert!(!missing.exists());
    assert!(backups(&path).is_empty());
}

#[tokio::test]
async fn password_never_printed() {
    let Some(admin_url) = pg_admin_url() else {
        return;
    };
    let source = business().await;
    let path = source.sqlite_path();
    let mut errors = Vec::new();
    for url in [
        "postgres://u:secret@127.0.0.1:1/gridflow".to_owned(),
        "postgres://u:secret@127.0.0.1:1/gridflow?password=secret".to_owned(),
        {
            let mut url = Url::parse(&admin_url).unwrap();
            url.set_password(Some("secret")).unwrap();
            url.to_string()
        },
    ] {
        let error = migrate(&path, &url).await.unwrap_err();
        assert_eq!(error.code(), "target", "{error}");
        errors.push(error);
    }
    errors.push(MigrateError::NotPostgres);

    let role = format!("gridflow_role_{}", Uuid::now_v7().simple());
    let password = format!("secret{}", Uuid::now_v7().simple());
    pg_execute(
        &admin_url,
        format!("CREATE ROLE {role} LOGIN PASSWORD '{password}'"),
    )
    .await;
    let (database, url) = PgDatabase::create(&admin_url).await;
    let guard = RoleGuard {
        admin_url: admin_url.clone(),
        role: role.clone(),
        database: Some(database),
    };
    let name = Url::parse(&url)
        .unwrap()
        .path()
        .trim_start_matches('/')
        .to_owned();
    pg_execute(
        &admin_url,
        format!("ALTER DATABASE \"{name}\" OWNER TO {role}"),
    )
    .await;
    let mut target = Url::parse(&url).unwrap();
    target.set_username(&role).unwrap();
    target.set_password(Some(&password)).unwrap();
    let summary = migrate(&path, target.as_str()).await.unwrap();
    let shown = summary.to_string();
    assert!(shown.contains(&role), "{shown}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(!format!("{summary:?}").contains("secret"));
    errors.push(migrate(&path, target.as_str()).await.unwrap_err());
    drop(guard);

    for error in &errors {
        assert!(!error.to_string().contains("secret"), "{error}");
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    assert_eq!(errors.last().unwrap(), &MigrateError::TargetNotEmpty);
}
