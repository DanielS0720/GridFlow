use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::NaiveDate;
use futures::FutureExt;
use gridflow_core::{AccountRef, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{Store, StoreError};
use gridflow_store_postgres::PgStore;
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
