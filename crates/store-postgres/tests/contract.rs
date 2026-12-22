use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{NaiveDate, Utc};
use futures::FutureExt;
use gridflow_core::{
    AccountRef, Currency, IsrBasis, IsrConfig, JournalEntry, JournalLine, SystemAccount, TaxRegime,
};
use gridflow_store::{
    AdjustmentKind, BusinessSettings, IdempotencyRecord, NewUser, Operation, OperationKind,
    OperationStatus, Role, Store, StoreError,
};
use gridflow_store_postgres::PgStore;
use sqlx::migrate::Migrator;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tracing_subscriber::fmt::MakeWriter;
use url::Url;
use uuid::Uuid;

const URL_VAR: &str = "GRIDFLOW_TEST_PG_URL";

async fn admin_connection(admin_url: &str) -> PgConnection {
    PgConnection::connect(admin_url)
        .await
        .expect("connect to GRIDFLOW_TEST_PG_URL")
}

async fn fresh_database(admin_url: &str, created: &Mutex<Vec<String>>) -> String {
    let name = format!("gridflow_test_{}", Uuid::now_v7().simple());
    let mut admin = admin_connection(admin_url).await;
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
        .execute(&mut admin)
        .await
        .expect("create the test database");
    admin.close().await.expect("close the admin connection");
    created.lock().unwrap().push(name.clone());

    let mut url = Url::parse(admin_url).expect("GRIDFLOW_TEST_PG_URL is a URL");
    url.set_path(&name);
    url.to_string()
}

async fn fresh_store(admin_url: &str, created: &Mutex<Vec<String>>) -> PgStore {
    let url = fresh_database(admin_url, created).await;
    PgStore::connect(&url)
        .await
        .expect("connect to the test database")
}

async fn drop_databases(admin_url: &str, created: &Mutex<Vec<String>>) {
    let names = std::mem::take(&mut *created.lock().unwrap());
    let mut admin = admin_connection(admin_url).await;
    for name in names {
        sqlx::raw_sql(AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
        )))
        .execute(&mut admin)
        .await
        .expect("drop the test database");
    }
}

#[tokio::test]
async fn postgres_satisfies_contract() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Arc::new(Mutex::new(Vec::new()));
    let factory_url = admin_url.clone();
    let factory_created = Arc::clone(&created);
    let outcome = AssertUnwindSafe(gridflow_store::contract::run_all(move || {
        let admin_url = factory_url.clone();
        let created = Arc::clone(&factory_created);
        Box::pin(async move { fresh_store(&admin_url, &created).await })
    }))
    .catch_unwind()
    .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

#[tokio::test]
async fn postgres_satisfies_concurrent_contract() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Arc::new(Mutex::new(Vec::new()));
    let factory_url = admin_url.clone();
    let factory_created = Arc::clone(&created);
    let outcome = AssertUnwindSafe(gridflow_store::contract::run_concurrent(move || {
        let admin_url = factory_url.clone();
        let created = Arc::clone(&factory_created);
        Box::pin(async move { fresh_store(&admin_url, &created).await })
    }))
    .catch_unwind()
    .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

#[tokio::test]
async fn postgres_backup_is_unsupported() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let store = fresh_store(&admin_url, &created).await;
    let dir = std::env::temp_dir().join(format!("gridflow-pg-backup-{}", Uuid::now_v7()));
    let target = dir.join("backup.db");
    let outcome = store.backup_to(&target).await;
    let written = target.exists();
    drop(store);
    drop_databases(&admin_url, &created).await;
    assert_eq!(outcome, Err(StoreError::Unsupported("backup")));
    assert!(!written, "an unsupported backup writes nothing");
}

#[tokio::test]
async fn a_failure_after_the_header_rolls_the_whole_post_back() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(rolled_back_post(&url))
        .catch_unwind()
        .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

async fn rolled_back_post(url: &str) {
    let store = PgStore::connect(url)
        .await
        .expect("connect to the test database");
    let mut admin = PgConnection::connect(url)
        .await
        .expect("connect to the test database");
    sqlx::raw_sql(
        "ALTER TABLE journal_lines ADD CONSTRAINT refuse_second_line CHECK (line_no < 1)",
    )
    .execute(&mut admin)
    .await
    .expect("add the failing constraint");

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
    admin.close().await.expect("close the connection");
}

const BROKEN_SOURCE_PAIRS: [&str; 4] = [
    "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
     VALUES ('00000000-0000-0000-0000-000000000001', NULL, NULL, 1)",
    "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
     VALUES ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000002',
             '00000000-0000-0000-0000-000000000003', 1)",
    "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind, tax,
     total, subtotal_base, tax_base, source_operation_id, source_line_no)
     VALUES ('00000000-0000-0000-0000-000000000001', 0, 'x', 1, 'exempt', 0, 1, 1, 0,
             '00000000-0000-0000-0000-000000000004', NULL)",
    "INSERT INTO operation_lines (operation_id, line_no, description, subtotal, tax_kind, tax,
     total, subtotal_base, tax_base, source_operation_id, source_line_no)
     VALUES ('00000000-0000-0000-0000-000000000001', 0, 'x', 1, 'exempt', 0, 1, 1, 0, NULL, 0)",
];

#[tokio::test]
async fn source_pair_checks_refuse_half_a_source() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(refused_source_pairs(&url))
        .catch_unwind()
        .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

async fn refused_source_pairs(url: &str) {
    let store = PgStore::connect(url)
        .await
        .expect("connect to the test database");
    let mut admin = PgConnection::connect(url)
        .await
        .expect("connect to the test database");
    for sql in BROKEN_SOURCE_PAIRS {
        let error = sqlx::raw_sql(sql).execute(&mut admin).await.unwrap_err();
        let code = error
            .as_database_error()
            .and_then(|error| error.code())
            .map(|code| code.into_owned());
        assert_eq!(code.as_deref(), Some("23514"), "{sql}: {error}");
    }
    admin.close().await.expect("close the connection");
    drop(store);
}

const LEGACY_PRODUCTS: [(u128, &str, Option<&str>); 8] = [
    (1, "Cable", Some("abc-1")),
    (2, "CABLE", Some("ABC-1")),
    (3, "Cable (2)", None),
    (4, "cable ", Some("ABC-1-2")),
    (5, "Café", Some("cafe")),
    (6, "Cafe", Some("café")),
    (7, "Árbol", None),
    (8, "árbol", None),
];

type KeyedProduct = (String, Option<String>, Option<String>, Option<String>);

const MIGRATED_PRODUCTS: [(&str, Option<&str>, Option<&str>, &str); 8] = [
    ("Cable", Some("abc-1"), Some("abc-1"), "cable"),
    ("CABLE (3)", Some("ABC-1-3"), Some("abc-1-3"), "cable (3)"),
    ("Cable (2)", None, None, "cable (2)"),
    ("cable (4)", Some("ABC-1-2"), Some("abc-1-2"), "cable (4)"),
    ("Café", Some("cafe"), Some("cafe"), "café"),
    ("Cafe", Some("café"), Some("café"), "cafe"),
    ("Árbol", None, None, "árbol"),
    ("árbol (2)", None, None, "árbol (2)"),
];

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

async fn legacy_database(url: &str) {
    legacy_database_with(url, &LEGACY_PRODUCTS).await;
}

async fn legacy_database_with(url: &str, products: &[(u128, &str, Option<&str>)]) {
    drop(
        PgStore::connect(url)
            .await
            .expect("connect to the test database"),
    );
    let mut admin = PgConnection::connect(url)
        .await
        .expect("connect to the test database");
    for (number, name, sku) in products {
        sqlx::query(
            "INSERT INTO products (id, sku, name, kind, serial_tracked, unit, active, created_at)
             VALUES ($1, $2, $3, 'resale', FALSE, 'pza', TRUE, now())",
        )
        .bind(Uuid::from_u128(*number))
        .bind(sku)
        .bind(name)
        .execute(&mut admin)
        .await
        .expect("insert a product that has no keys yet");
    }
    admin.close().await.expect("close the connection");
}

async fn stored_keys(url: &str) -> Vec<KeyedProduct> {
    let mut admin = PgConnection::connect(url)
        .await
        .expect("connect to the test database");
    let rows = sqlx::query_as("SELECT name, sku, sku_key, name_key FROM products ORDER BY id")
        .fetch_all(&mut admin)
        .await
        .expect("read the keys");
    admin.close().await.expect("close the connection");
    rows
}

fn expected_keys() -> Vec<KeyedProduct> {
    MIGRATED_PRODUCTS
        .iter()
        .map(|(name, sku, sku_key, name_key)| {
            (
                (*name).to_owned(),
                sku.map(str::to_owned),
                sku_key.map(str::to_owned),
                Some((*name_key).to_owned()),
            )
        })
        .collect()
}

#[tokio::test]
async fn backfill_renames_existing_duplicates() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(backfilled_duplicates(&url))
        .catch_unwind()
        .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

async fn backfilled_duplicates(url: &str) {
    legacy_database(url).await;
    let store = PgStore::connect(url)
        .await
        .expect("connect to the test database");
    let products = store.list_products().await.expect("list_products");
    let stored: Vec<(&str, Option<&str>)> = products
        .iter()
        .map(|product| (product.name.as_str(), product.sku.as_deref()))
        .collect();
    let expected = expected_keys();
    let texts: Vec<(&str, Option<&str>)> = MIGRATED_PRODUCTS
        .iter()
        .map(|(name, sku, _, _)| (*name, *sku))
        .collect();
    assert_eq!(stored, texts);
    assert_eq!(stored_keys(url).await, expected);
    drop(store);

    drop(
        PgStore::connect(url)
            .await
            .expect("connect to the test database"),
    );
    assert_eq!(
        stored_keys(url).await,
        expected,
        "a second start changes nothing"
    );
}

#[tokio::test]
async fn servers_starting_together_backfill_once() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(concurrent_backfill(&url))
        .catch_unwind()
        .await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

async fn concurrent_backfill(url: &str) {
    legacy_database(url).await;
    let (first, second, third) = tokio::join!(
        PgStore::connect(url),
        PgStore::connect(url),
        PgStore::connect(url)
    );
    drop((
        first.expect("the first server starts"),
        second.expect("the second server starts"),
        third.expect("the third server starts"),
    ));
    assert_eq!(stored_keys(url).await, expected_keys());
}

#[tokio::test]
async fn backfill_logs_a_warning_naming_each_renamed_product() {
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(logged_renames(&url)).catch_unwind().await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

async fn logged_renames(url: &str) {
    legacy_database_with(
        url,
        &[
            (9001, "Cable", None),
            (9002, "CABLE", None),
            (9003, "Other", None),
        ],
    )
    .await;
    let logs = captured_logs();
    let warned = |number: u128| {
        let id = Uuid::from_u128(number).to_string();
        logs.text()
            .lines()
            .filter(|line| line.contains("WARN") && line.contains(&id))
            .count()
    };
    drop(
        PgStore::connect(url)
            .await
            .expect("connect to the test database"),
    );
    assert_eq!(
        (warned(9001), warned(9002), warned(9003)),
        (0, 1, 0),
        "{}",
        logs.text()
    );
}

fn owner() -> NewUser {
    NewUser {
        username: "boss".to_owned(),
        display_name: "Boss".to_owned(),
        password_hash: "hash".to_owned(),
        role: Role::Owner,
    }
}

type ProfileRow = (i32, String, String, String);

async fn profile_rows(conn: &mut PgConnection) -> Vec<ProfileRow> {
    sqlx::query_as("SELECT id, brand_primary, brand_secondary, brand_accent FROM business_profile")
        .fetch_all(conn)
        .await
        .expect("read the profile")
}

fn default_profile() -> Vec<ProfileRow> {
    vec![(
        1,
        "#1F2937".to_owned(),
        "#4B5563".to_owned(),
        "#1565C0".to_owned(),
    )]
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

/// Applies the first `through` migrations to the database at `url` and returns a connection to it.
async fn older_database(url: &str, through: usize) -> PgConnection {
    let dir = std::env::temp_dir().join(format!("gridflow-pg-v{through}-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create the scratch directory");
    for (name, sql) in &MIGRATIONS_THROUGH_8[..through] {
        std::fs::write(dir.join(name), sql).expect("write a migration");
    }
    let migrator = Migrator::new(dir.as_path()).await.expect("read migrations");
    let mut conn = PgConnection::connect(url)
        .await
        .expect("connect to the test database");
    migrator
        .run(&mut conn)
        .await
        .expect("apply the older migrations");
    std::fs::remove_dir_all(&dir).ok();
    conn
}

async fn v6_database(url: &str, populated: bool) {
    let mut conn = older_database(url, 6).await;
    if populated {
        sqlx::raw_sql(
            "INSERT INTO settings (id, business_name, base_currency, closed_through, serial_threshold)
             VALUES (1, 'Old Acme', 'USD', '2026-06-30', 777);
             INSERT INTO users (id, username, display_name, password_hash, role, active, created_at)
             VALUES ('00000000-0000-7000-8000-0000000000b1', 'boss', 'Boss', 'hash', 'owner', TRUE,
                     now());",
        )
        .execute(&mut conn)
        .await
        .expect("insert a v6 installation");
    }
    conn.close().await.expect("close the connection");
}

async fn with_database<F, Fut>(check: F)
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let Ok(admin_url) = std::env::var(URL_VAR) else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "{URL_VAR} must be set when CI=true"
        );
        println!("skipping: {URL_VAR} not set");
        return;
    };
    let created = Mutex::new(Vec::new());
    let url = fresh_database(&admin_url, &created).await;
    let outcome = AssertUnwindSafe(check(url)).catch_unwind().await;
    drop_databases(&admin_url, &created).await;
    if let Err(payload) = outcome {
        resume_unwind(payload);
    }
}

#[tokio::test]
async fn migration_7_gives_a_populated_database_a_profile_and_default_report_settings() {
    with_database(|url| async move {
        v6_database(&url, true).await;
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        assert_eq!(store.schema_version().await, Ok(13));
        let settings = store.settings().await.expect("settings");
        assert_eq!(settings.business_name, "Old Acme");
        assert_eq!(settings.serial_threshold, Some(777));
        assert_eq!(settings.fiscal_year_start_month, 1);
        assert_eq!(settings.isr.regime, TaxRegime::None);
        assert_eq!(settings.isr.rate_bp, None);
        assert_eq!(settings.isr.basis, None);
        assert_eq!(settings.report_language, "es");
        assert_eq!(settings.vat_rates_bp, vec![1600, 800, 0]);

        let mut conn = PgConnection::connect(&url)
            .await
            .expect("connect to the test database");
        assert_eq!(profile_rows(&mut conn).await, default_profile());
        let logos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM business_logo")
            .fetch_one(&mut conn)
            .await
            .expect("count logos");
        assert_eq!(logos, 0);
        conn.close().await.expect("close the connection");
    })
    .await;
}

#[tokio::test]
async fn malformed_stored_vat_rates_are_a_store_error() {
    with_database(|url| async move {
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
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
            .expect("initialize");
        let mut conn = PgConnection::connect(&url)
            .await
            .expect("connect to the test database");
        for stored in ["", "16%", "1600,,0", "1600, 800", "-1"] {
            sqlx::query("UPDATE settings SET vat_rates_bp = $1 WHERE id = 1")
                .bind(stored)
                .execute(&mut conn)
                .await
                .expect("store a malformed value");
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
        conn.close().await.expect("close the connection");
    })
    .await;
}

#[tokio::test]
async fn migration_7_leaves_an_empty_database_without_a_profile_until_initialize() {
    with_database(|url| async move {
        v6_database(&url, false).await;
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        let mut conn = PgConnection::connect(&url)
            .await
            .expect("connect to the test database");
        assert!(profile_rows(&mut conn).await.is_empty());
        store
            .initialize(
                BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
                owner(),
                Vec::new(),
            )
            .await
            .expect("initialize");
        assert_eq!(profile_rows(&mut conn).await, default_profile());
        conn.close().await.expect("close the connection");
    })
    .await;
}

#[tokio::test]
async fn initialize_writes_the_report_settings() {
    with_database(|url| async move {
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        let mut settings =
            BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap());
        settings.fiscal_year_start_month = 7;
        settings.isr = IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(1500),
            basis: Some(IsrBasis::Income),
        };
        settings.report_language = "en".to_owned();
        store
            .initialize(settings.clone(), owner(), Vec::new())
            .await
            .expect("initialize");
        assert_eq!(store.settings().await, Ok(settings));
    })
    .await;
}

#[tokio::test]
async fn a_failed_initialize_leaves_no_profile_row() {
    with_database(|url| async move {
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        let duplicated = vec![
            gridflow_store::NewCategory {
                name: "Ventas".to_owned(),
                level: gridflow_core::CategoryLevel::Revenue,
            };
            2
        ];
        assert_eq!(
            store
                .initialize(
                    BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
                    owner(),
                    duplicated,
                )
                .await,
            Err(StoreError::Conflict("name_taken"))
        );
        let mut conn = PgConnection::connect(&url)
            .await
            .expect("connect to the test database");
        assert!(profile_rows(&mut conn).await.is_empty());
        conn.close().await.expect("close the connection");
    })
    .await;
}

async fn sql_state(conn: &mut PgConnection, sql: &str) -> Option<String> {
    match sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .execute(&mut *conn)
        .await
    {
        Ok(_) => None,
        Err(error) => error
            .as_database_error()
            .and_then(|error| error.code())
            .map(|code| code.into_owned()),
    }
}

#[tokio::test]
async fn report_settings_and_identity_tables_enforce_their_checks() {
    with_database(|url| async move {
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        let mut conn = PgConnection::connect(&url)
            .await
            .expect("connect to the test database");
        sqlx::raw_sql(
            "INSERT INTO settings (id, business_name, base_currency) VALUES (1, 'Acme', 'MXN')",
        )
        .execute(&mut conn)
        .await
        .expect("insert settings");
        for set in [
            "fiscal_year_start_month = 0",
            "fiscal_year_start_month = 13",
            "tax_regime = 'resico'",
            "isr_rate_bp = 0",
            "isr_rate_bp = 10001",
            "isr_basis = 'revenue'",
            "report_language = 'fr'",
        ] {
            assert_eq!(
                sql_state(
                    &mut conn,
                    &format!("UPDATE settings SET {set} WHERE id = 1")
                )
                .await
                .as_deref(),
                Some("23514"),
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
            assert_eq!(
                sql_state(
                    &mut conn,
                    &format!("UPDATE settings SET {set} WHERE id = 1")
                )
                .await,
                None,
                "{set}"
            );
        }
        assert_eq!(
            sql_state(&mut conn, "INSERT INTO business_profile (id) VALUES (2)")
                .await
                .as_deref(),
            Some("23514"),
            "there is only one profile"
        );
        assert_eq!(
            sql_state(
                &mut conn,
                "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
                 VALUES (2, 'image/png', '\\x00', '\\x00', now())"
            )
            .await
            .as_deref(),
            Some("23514"),
            "there is only one logo"
        );
        assert_eq!(
            sql_state(
                &mut conn,
                "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
                 VALUES (1, 'image/gif', '\\x00', '\\x00', now())"
            )
            .await
            .as_deref(),
            Some("23514"),
            "only PNG, JPEG and SVG logos"
        );
        for media_type in ["image/png", "image/jpeg", "image/svg+xml"] {
            assert_eq!(
                sql_state(
                    &mut conn,
                    &format!(
                        "INSERT INTO business_logo (id, media_type, bytes, sha256, updated_at)
                         VALUES (1, '{media_type}', '\\x00', '\\x00', now())
                         ON CONFLICT (id) DO UPDATE SET media_type = EXCLUDED.media_type"
                    )
                )
                .await,
                None,
                "{media_type}"
            );
        }
        conn.close().await.expect("close the connection");
        drop(store);
    })
    .await;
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
    with_database(|url| async move {
        let mut conn = older_database(&url, 7).await;
        sqlx::raw_sql(AssertSqlSafe(v7_adjustment_rows("TRUE", "now()")))
            .execute(&mut conn)
            .await
            .expect("insert version 7 adjustments");
        conn.close().await.expect("close the connection");

        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        assert_eq!(store.schema_version().await, Ok(13));
        assert_eq!(backfilled_kinds(&store).await, expected_backfill());
    })
    .await;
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
    with_database(|url| async move {
        let mut conn = older_database(&url, 8).await;
        sqlx::raw_sql(AssertSqlSafe(v8_open_item_rows("TRUE", "FALSE", "now()")))
            .execute(&mut conn)
            .await
            .expect("insert version 8 open items");
        conn.close().await.expect("close the connection");

        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        assert_eq!(store.schema_version().await, Ok(13));
        assert_backfilled_open_items(&store).await;
    })
    .await;
}

const LAYER_LOOKUPS: [&str; 3] = [
    "SELECT SUM(quantity) FROM inventory_consumptions WHERE layer_id = '00000000-0000-7000-8000-000000000001'",
    "SELECT SUM(amount) FROM cost_adjustments WHERE layer_id = '00000000-0000-7000-8000-000000000001'",
    "SELECT SUM(amount) FROM cost_adjustments WHERE serial_item_id = '00000000-0000-7000-8000-000000000001'",
];

#[tokio::test]
async fn migration_10_lets_stock_lookups_by_layer_and_serial_item_use_an_index() {
    with_database(|url| async move {
        let store = PgStore::connect(&url)
            .await
            .expect("connect to the test database");
        assert_eq!(store.schema_version().await, Ok(13));
        drop(store);
        let mut conn = PgConnection::connect(&url).await.expect("connect");
        sqlx::raw_sql("SET enable_seqscan = off")
            .execute(&mut conn)
            .await
            .expect("disable sequential scans");
        for lookup in LAYER_LOOKUPS {
            let plan: Vec<(String,)> = sqlx::query_as(AssertSqlSafe(format!("EXPLAIN {lookup}")))
                .fetch_all(&mut conn)
                .await
                .expect("explain");
            let plan = plan.into_iter().map(|(line,)| line).collect::<Vec<_>>();
            assert!(
                plan.iter().all(|line| !line.contains("Seq Scan")),
                "{lookup}: {plan:?}"
            );
        }
        conn.close().await.expect("close the connection");
    })
    .await;
}

async fn advisory_waiters(conn: &mut PgConnection) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM pg_locks
         WHERE locktype = 'advisory' AND NOT granted
               AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .fetch_one(conn)
    .await
    .expect("read pg_locks")
}

#[tokio::test]
async fn second_claim_waits_for_the_first() {
    with_database(|url| async move {
        let store = Arc::new(
            PgStore::connect(&url)
                .await
                .expect("connect to the test database"),
        );
        let mxn = Currency::parse("MXN").unwrap();
        let owner = store
            .initialize(
                BusinessSettings::new("Acme".to_owned(), mxn),
                NewUser {
                    username: "owner".to_owned(),
                    display_name: "Owner".to_owned(),
                    password_hash: "hash".to_owned(),
                    role: Role::Owner,
                },
                Vec::new(),
            )
            .await
            .expect("initialize");
        let on = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let line = |account, debit, credit| JournalLine {
            account: AccountRef::System(account),
            debit,
            credit,
            category_id: None,
        };
        let entry = JournalEntry::new(
            on,
            "sale".to_owned(),
            vec![
                line(SystemAccount::Inventory, 100, 0),
                line(SystemAccount::Revenue, 0, 100),
            ],
        )
        .unwrap();
        let operation = Operation {
            id: Uuid::now_v7(),
            kind: OperationKind::Sale,
            date: on,
            contact_id: None,
            currency: mxn,
            rate: None,
            memo: String::new(),
            status: OperationStatus::Active,
            related_id: None,
            cancels_id: None,
            journal_entry_id: entry.id,
            created_by: owner.id,
            created_at: Utc::now(),
        };
        let record = IdempotencyRecord {
            key: Uuid::now_v7(),
            user_id: owner.id,
            request_hash: [7; 32],
            operation_id: operation.id,
            warnings_json: "[]".to_owned(),
        };

        let mut first = store.begin().await.expect("begin");
        assert_eq!(first.claim_idempotency_key(record.key).await, Ok(None));
        let mut unrelated = store.begin().await.expect("begin");
        assert_eq!(
            unrelated.claim_idempotency_key(Uuid::now_v7()).await,
            Ok(None)
        );
        drop(unrelated);
        let second = tokio::spawn({
            let store = Arc::clone(&store);
            let key = record.key;
            async move {
                let mut tx = store.begin().await.expect("begin");
                tx.claim_idempotency_key(key).await
            }
        });
        let mut watcher = PgConnection::connect(&url).await.expect("connect");
        tokio::time::timeout(Duration::from_secs(30), async {
            while advisory_waiters(&mut watcher).await == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the second claim waits");
        first
            .post_journal_entry(&entry)
            .await
            .expect("post_journal_entry");
        first
            .insert_operation(&operation)
            .await
            .expect("insert_operation");
        first
            .insert_idempotency_record(&record)
            .await
            .expect("insert_idempotency_record");
        assert!(!second.is_finished());
        first.commit().await.expect("commit");

        assert_eq!(second.await.expect("second claim"), Ok(Some(record)));
        watcher.close().await.expect("close the connection");
    })
    .await;
}
