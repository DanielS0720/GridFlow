mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use common::{
    ServerOptions, TestApp, assert_error, created, engines_at, patch, spawn_app_at, spawn_app_with,
    vat16,
};
use gridflow_api::BackupLimiter;
use gridflow_store::{OperationFilter, OperationKind, Store};
use gridflow_store_sqlite::SqliteStore;
use reqwest::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use serde_json::{Value, json};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, SqliteConnection};
use tempfile::TempDir;
use tokio::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::const_new(());

const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 2, 10).unwrap()
}

async fn service(app: &TestApp, token: &str) -> String {
    let product = created(
        app,
        "/products",
        token,
        "product",
        &json!({ "name": "Repair", "kind": "service", "unit": "hr" }),
    )
    .await;
    product["id"].as_str().unwrap().to_owned()
}

fn sale(product_id: &str, memo: &str) -> Value {
    json!({
        "date": "2027-02-01",
        "currency": "MXN",
        "memo": memo,
        "payment": { "type": "credit" },
        "lines": [{ "product_id": product_id, "quantity": "1", "unit_price": 10000, "tax": vat16() }],
    })
}

async fn download(app: &TestApp, query: &str, token: Option<&str>) -> reqwest::Response {
    let mut request = app.client.get(app.url(&format!("/api/v1/backup{query}")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

async fn error_of(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

fn url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn backup_dirs() -> BTreeSet<PathBuf> {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("gridflow-backup-"))
        })
        .collect()
}

async fn checked_copy(path: &Path) {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
    let (debit, credit): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(debit), 0), COALESCE(SUM(credit), 0) FROM journal_lines",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(debit, credit);
    let unbalanced: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM (SELECT entry_id FROM journal_lines GROUP BY entry_id HAVING SUM(debit) <> SUM(credit))",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(unbalanced, 0);
    let orphans: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM operations o LEFT JOIN journal_entries j ON j.id = o.journal_entry_id WHERE j.id IS NULL",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(orphans, 0);
    let entries_without_lines: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM operations o WHERE NOT EXISTS (SELECT 1 FROM journal_lines l WHERE l.entry_id = o.journal_entry_id)",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(entries_without_lines, 0);
    conn.close().await.unwrap();
}

#[tokio::test]
async fn owner_downloads_backup() {
    let _serial = SERIAL.lock().await;
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let repair = service(&app, &token).await;
        created(
            &app,
            "/sales",
            &token,
            "operation",
            &sale(&repair, "Backed up"),
        )
        .await;

        let response = download(&app, "", Some(&token)).await;
        if app.engine == "postgres" {
            let (status, body) = error_of(response).await;
            assert_error(&app, (status, body.clone()), 409, "backup_not_supported");
            assert_eq!(
                body["message"],
                "this server keeps its data in PostgreSQL; back it up with pg_dump (see the README)"
            );
            continue;
        }

        assert_eq!(response.status(), 200);
        let headers = response.headers().clone();
        assert_eq!(headers[CONTENT_TYPE], "application/octet-stream");
        assert_eq!(
            headers[CONTENT_DISPOSITION],
            "attachment; filename=\"gridflow-respaldo-2027-02-10.db\""
        );
        assert_eq!(headers[CACHE_CONTROL], "no-store");
        let bytes = response.bytes().await.unwrap();
        assert!(bytes.starts_with(SQLITE_HEADER));

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("downloaded.db");
        std::fs::write(&path, &bytes).unwrap();
        let copy = SqliteStore::connect_existing(&url(&path)).await.unwrap();
        let sales = copy
            .list_operations(OperationFilter {
                kind: Some(OperationKind::Sale),
                ..OperationFilter::default()
            })
            .await
            .unwrap();
        assert_eq!(sales.len(), 1);
        assert_eq!(sales[0].operation.memo, "Backed up");
        drop(copy);

        let english = download(&app, "?lang=en", Some(&token)).await;
        assert_eq!(english.status(), 200);
        assert_eq!(
            english.headers()[CONTENT_DISPOSITION],
            "attachment; filename=\"gridflow-backup-2027-02-10.db\""
        );
        english.bytes().await.unwrap();

        let (status, body) = patch(
            &app,
            "/settings",
            &token,
            &json!({ "report_language": "en" }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        let by_settings = download(&app, "", Some(&token)).await;
        assert_eq!(
            by_settings.headers()[CONTENT_DISPOSITION],
            "attachment; filename=\"gridflow-backup-2027-02-10.db\""
        );
        by_settings.bytes().await.unwrap();
        let spanish = download(&app, "?lang=es", Some(&token)).await;
        assert_eq!(
            spanish.headers()[CONTENT_DISPOSITION],
            "attachment; filename=\"gridflow-respaldo-2027-02-10.db\""
        );
        spanish.bytes().await.unwrap();

        let (status, body) = error_of(download(&app, "?lang=fr", Some(&token)).await).await;
        assert_error(&app, (status, body), 422, "validation_error");
        let (status, body) = error_of(download(&app, "?format=zip", Some(&token)).await).await;
        assert_error(&app, (status, body), 422, "validation_error");
    }
}

#[tokio::test]
async fn backup_is_owner_only() {
    let _serial = SERIAL.lock().await;
    for app in engines_at(today()).await {
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        for token in [&bookkeeper, &viewer] {
            let (status, body) = error_of(download(&app, "", Some(token)).await).await;
            assert_error(&app, (status, body), 403, "forbidden");
            let (status, body) = error_of(download(&app, "?lang=fr", Some(token)).await).await;
            assert_error(&app, (status, body), 403, "forbidden");
        }
        let (status, body) = error_of(download(&app, "", None).await).await;
        assert_error(&app, (status, body), 401, "unauthenticated");
    }
}

#[tokio::test]
async fn backup_before_setup_is_not_initialized() {
    let _serial = SERIAL.lock().await;
    let app = spawn_app_at(today()).await;
    let (status, body) = error_of(download(&app, "", Some("not-a-token")).await).await;
    assert_error(&app, (status, body), 409, "not_initialized");
}

#[tokio::test]
async fn backup_while_writing_is_consistent() {
    let _serial = SERIAL.lock().await;
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let repair = service(&app, &token).await;

    let writes = (0..20).map(|n| {
        let app = &app;
        let token = &token;
        let body = sale(&repair, &format!("Sale {n}"));
        async move {
            let response = app
                .client
                .post(app.url("/api/v1/sales"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 201);
        }
    });
    let backups = (0..3).map(|_| async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let response = download(&app, "", Some(&token)).await;
        assert_eq!(response.status(), 200);
        response.bytes().await.unwrap()
    });
    let (_, copies) = tokio::join!(
        futures::future::join_all(writes),
        futures::future::join_all(backups)
    );

    let dir = TempDir::new().unwrap();
    for (n, bytes) in copies.iter().enumerate() {
        assert!(bytes.starts_with(SQLITE_HEADER));
        let path = dir.path().join(format!("copy-{n}.db"));
        std::fs::write(&path, bytes).unwrap();
        checked_copy(&path).await;
    }
}

#[tokio::test]
async fn backup_leaves_no_temp_files() {
    let _serial = SERIAL.lock().await;
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let before = backup_dirs();

    let response = download(&app, "", Some(&token)).await;
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap();
    let mut left = backup_dirs();
    for _ in 0..100 {
        if left.is_subset(&before) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        left = backup_dirs();
    }
    assert!(left.is_subset(&before), "{left:?}");

    let mut abandoned = download(&app, "", Some(&token)).await;
    assert_eq!(abandoned.status(), 200);
    abandoned.chunk().await.unwrap();
    drop(abandoned);
    let mut left = backup_dirs();
    for _ in 0..250 {
        if left.is_subset(&before) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        left = backup_dirs();
    }
    assert!(left.is_subset(&before), "{left:?}");
}

async fn add_filler(app: &TestApp) {
    let options = SqliteConnectOptions::new().filename(app.sqlite_path());
    let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::raw_sql("CREATE TABLE filler AS SELECT randomblob(33554432) AS bytes")
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_reading_does_not_block_other_backups() {
    let _serial = SERIAL.lock().await;
    let app = spawn_app_with(ServerOptions {
        backup: BackupLimiter::new(Duration::from_secs(20)).with_stall(Duration::from_secs(1)),
        ..ServerOptions::default()
    })
    .await;
    let token = app.owner_token().await;
    add_filler(&app).await;

    let mut stalled = download(&app, "", Some(&token)).await;
    assert_eq!(stalled.status(), 200);
    stalled.chunk().await.unwrap();
    let second = download(&app, "", Some(&token)).await;
    assert_eq!(second.status(), 200);
    let length = second.content_length().unwrap();
    assert_eq!(second.bytes().await.unwrap().len() as u64, length);
    assert!(stalled.bytes().await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn second_backup_waits_then_is_busy() {
    let _serial = SERIAL.lock().await;
    let wait = Duration::from_secs(1);
    let app = spawn_app_with(ServerOptions {
        backup: BackupLimiter::new(wait),
        ..ServerOptions::default()
    })
    .await;
    let token = app.owner_token().await;
    add_filler(&app).await;

    let mut first = download(&app, "", Some(&token)).await;
    assert_eq!(first.status(), 200);
    first.chunk().await.unwrap();
    let started = Instant::now();
    let refused = download(&app, "", Some(&token)).await;
    assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
    assert_eq!(refused.headers()["retry-after"], "5");
    assert_error(&app, error_of(refused).await, 503, "server_busy");
    let (status, body) = error_of(download(&app, "?lang=fr", Some(&token)).await).await;
    assert_error(&app, (status, body), 422, "validation_error");

    let (second, ()) = tokio::join!(download(&app, "", Some(&token)), async { drop(first) });
    assert_eq!(second.status(), 200);
    second.bytes().await.unwrap();
    let third = download(&app, "", Some(&token)).await;
    assert_eq!(third.status(), 200);
}
