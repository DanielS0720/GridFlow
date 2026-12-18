use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use futures::FutureExt;
use gridflow_core::{AccountRef, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{Store, StoreError};
use gridflow_store_postgres::PgStore;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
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
