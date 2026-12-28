#![allow(
    dead_code,
    reason = "each test binary uses a different part of this module"
)]

pub mod bakery;
pub mod binary;
pub mod scenario;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::NaiveDate;
use gridflow_api::clock::{Clock, FixedClock, SystemClock};
use gridflow_api::fx::{FxSource, install_crypto_provider};
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies, serve,
};
use gridflow_core::{AccountRef, SystemAccount};
use gridflow_store::Store;
use gridflow_store_postgres::PgStore;
use gridflow_store_sqlite::SqliteStore;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::Url;
use uuid::Uuid;

const PG_URL_VAR: &str = "GRIDFLOW_TEST_PG_URL";
const REQUIRE_PG_VAR: &str = "GRIDFLOW_REQUIRE_PG";
const OWNER_USERNAME: &str = "daniel";
const OWNER_PASSWORD: &str = "correct horse battery";
const STAFF_PASSWORD: &str = "another good password";

pub struct TestApp {
    pub base_url: String,
    pub database_url: String,
    pub client: reqwest::Client,
    pub engine: &'static str,
    shutdown: Option<oneshot::Sender<()>>,
    server: Option<JoinHandle<()>>,
    dir: Option<TempDir>,
    store: Option<Arc<dyn Store>>,
    database: Option<PgDatabase>,
}

impl TestApp {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    pub fn sqlite_path(&self) -> PathBuf {
        PathBuf::from(self.database_url.strip_prefix("sqlite://").unwrap())
    }

    pub fn store(&self) -> &Arc<dyn Store> {
        self.store.as_ref().unwrap()
    }

    pub async fn owner_token(&self) -> String {
        self.owner_token_with_base("MXN").await
    }

    pub async fn owner_token_with_base(&self, base_currency: &str) -> String {
        let response = self
            .client
            .post(self.url("/api/v1/setup"))
            .json(&json!({
                "business_name": "Acme Supplies",
                "base_currency": base_currency,
                "username": OWNER_USERNAME,
                "display_name": "Daniel Suarez",
                "password": OWNER_PASSWORD,
            }))
            .send()
            .await
            .unwrap();
        assert!(matches!(response.status().as_u16(), 201 | 409));
        self.login(OWNER_USERNAME, OWNER_PASSWORD).await
    }

    pub async fn bookkeeper_token(&self) -> String {
        self.staff_token("bookkeeper").await
    }

    pub async fn viewer_token(&self) -> String {
        self.staff_token("viewer").await
    }

    async fn staff_token(&self, role: &str) -> String {
        let owner = self.owner_token().await;
        let response = self
            .client
            .post(self.url("/api/v1/users"))
            .bearer_auth(owner)
            .json(&json!({
                "username": role,
                "display_name": "Maria Lopez",
                "password": STAFF_PASSWORD,
                "role": role,
            }))
            .send()
            .await
            .unwrap();
        assert!(matches!(response.status().as_u16(), 201 | 409));
        self.login(role, STAFF_PASSWORD).await
    }

    pub async fn login(&self, username: &str, password: &str) -> String {
        let response = self
            .client
            .post(self.url("/api/v1/auth/login"))
            .json(&json!({ "username": username, "password": password }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        body["token"].as_str().unwrap().to_owned()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        drop(self.store.take());
        drop(self.database.take());
        if let Some(dir) = self.dir.take() {
            remove_dir_when_released(dir.path());
        }
    }
}

fn remove_dir_when_released(path: &Path) {
    for _ in 0..100 {
        if std::fs::remove_dir_all(path).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub struct PgDatabase {
    admin_url: String,
    name: String,
}

impl PgDatabase {
    pub async fn create(admin_url: &str) -> (PgDatabase, String) {
        let name = format!("gridflow_test_{}", Uuid::now_v7().simple());
        let mut admin = PgConnection::connect(admin_url)
            .await
            .expect("connect to GRIDFLOW_TEST_PG_URL");
        sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
            .execute(&mut admin)
            .await
            .expect("create the test database");
        admin.close().await.expect("close the admin connection");
        let mut url = Url::parse(admin_url).expect("GRIDFLOW_TEST_PG_URL is a URL");
        url.set_path(&name);
        let database = PgDatabase {
            admin_url: admin_url.to_owned(),
            name,
        };
        (database, url.to_string())
    }
}

impl Drop for PgDatabase {
    fn drop(&mut self) {
        let admin_url = self.admin_url.clone();
        let name = self.name.clone();
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let mut admin = PgConnection::connect(&admin_url).await?;
                sqlx::raw_sql(AssertSqlSafe(format!(
                    "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
                )))
                .execute(&mut admin)
                .await?;
                admin.close().await
            })
        })
        .join();
        if !matches!(dropped, Ok(Ok(()))) {
            eprintln!("could not drop the test database {}", self.name);
        }
    }
}

#[derive(Clone)]
enum Target {
    Sqlite(String),
    Postgres(String),
}

async fn connect(target: &Target) -> Arc<dyn Store> {
    match target {
        Target::Sqlite(url) => Arc::new(SqliteStore::connect(url).await.unwrap()),
        Target::Postgres(url) => Arc::new(PgStore::connect(url).await.unwrap()),
    }
}

pub struct ServerOptions {
    pub render: RenderLimiter,
    pub backup: BackupLimiter,
    pub login: LoginLimiter,
    pub trusted_proxies: TrustedProxies,
    pub setup: SetupGate,
}

impl Default for ServerOptions {
    fn default() -> Self {
        ServerOptions {
            render: RenderLimiter::default(),
            backup: BackupLimiter::default(),
            login: LoginLimiter::default(),
            trusted_proxies: TrustedProxies::default(),
            setup: SetupGate::Open,
        }
    }
}

pub fn state(store: Arc<dyn Store>, options: ServerOptions) -> AppState {
    AppState {
        store,
        fx: None,
        clock: Arc::new(SystemClock),
        render: options.render,
        backup: options.backup,
        login: options.login,
        trusted_proxies: options.trusted_proxies,
        setup: options.setup,
    }
}

async fn start(
    engine: &'static str,
    target: Target,
    dir: Option<TempDir>,
    database: Option<PgDatabase>,
    fx: Option<Arc<dyn FxSource>>,
    clock: Arc<dyn Clock>,
    options: ServerOptions,
) -> TestApp {
    install_crypto_provider();
    let (shutdown, shutdown_signal) = oneshot::channel();
    let (ready, bound) = mpsc::channel::<SocketAddr>();
    let server_target = target.clone();
    let server = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let store = connect(&server_target).await;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap()).unwrap();
            let state = AppState {
                fx,
                clock,
                ..state(store, options)
            };
            serve(listener, state, async {
                let _ = shutdown_signal.await;
            })
            .await
            .unwrap();
        });
    });
    let address = bound.recv().unwrap();
    let database_url = match &target {
        Target::Sqlite(url) | Target::Postgres(url) => url.clone(),
    };
    TestApp {
        base_url: format!("http://{address}"),
        database_url,
        client: reqwest::Client::builder().no_proxy().build().unwrap(),
        engine,
        shutdown: Some(shutdown),
        server: Some(server),
        dir,
        store: Some(connect(&target).await),
        database,
    }
}

pub async fn spawn_app() -> TestApp {
    spawn_sqlite_app(None, Arc::new(SystemClock)).await
}

pub async fn spawn_app_at(today: NaiveDate) -> TestApp {
    spawn_sqlite_app(None, Arc::new(FixedClock(today))).await
}

pub async fn spawn_app_with_limiter(limiter: RenderLimiter) -> TestApp {
    let options = ServerOptions {
        render: limiter,
        ..ServerOptions::default()
    };
    spawn_app_with(options).await
}

pub async fn spawn_app_with(options: ServerOptions) -> TestApp {
    spawn_sqlite_app_with(None, Arc::new(SystemClock), options).await
}

async fn spawn_sqlite_app(fx: Option<Arc<dyn FxSource>>, clock: Arc<dyn Clock>) -> TestApp {
    spawn_sqlite_app_with(fx, clock, ServerOptions::default()).await
}

async fn spawn_sqlite_app_with(
    fx: Option<Arc<dyn FxSource>>,
    clock: Arc<dyn Clock>,
    options: ServerOptions,
) -> TestApp {
    spawn_sqlite_app_in(TempDir::new().unwrap(), fx, clock, options).await
}

pub async fn spawn_sqlite_app_on(dir: TempDir, today: NaiveDate) -> TestApp {
    spawn_sqlite_app_in(
        dir,
        None,
        Arc::new(FixedClock(today)),
        ServerOptions::default(),
    )
    .await
}

async fn spawn_sqlite_app_in(
    dir: TempDir,
    fx: Option<Arc<dyn FxSource>>,
    clock: Arc<dyn Clock>,
    options: ServerOptions,
) -> TestApp {
    let path = dir.path().join("test.db");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    start(
        "sqlite",
        Target::Sqlite(url),
        Some(dir),
        None,
        fx,
        clock,
        options,
    )
    .await
}

async fn spawn_postgres_app(
    admin_url: &str,
    fx: Option<Arc<dyn FxSource>>,
    clock: Arc<dyn Clock>,
) -> TestApp {
    let (database, url) = PgDatabase::create(admin_url).await;
    start(
        "postgres",
        Target::Postgres(url),
        None,
        Some(database),
        fx,
        clock,
        ServerOptions::default(),
    )
    .await
}

pub fn pg_admin_url() -> Option<String> {
    match std::env::var(PG_URL_VAR) {
        Ok(admin_url) => Some(admin_url),
        Err(_) => {
            assert!(
                std::env::var(REQUIRE_PG_VAR).as_deref() != Ok("1"),
                "{REQUIRE_PG_VAR}=1 needs {PG_URL_VAR}"
            );
            println!("skipping PostgreSQL: {PG_URL_VAR} not set");
            None
        }
    }
}

pub async fn spawn_postgres_app_on(database: PgDatabase, url: String, today: NaiveDate) -> TestApp {
    start(
        "postgres",
        Target::Postgres(url),
        None,
        Some(database),
        None,
        Arc::new(FixedClock(today)),
        ServerOptions::default(),
    )
    .await
}

pub async fn engines() -> Vec<TestApp> {
    engines_with(None, Arc::new(SystemClock)).await
}

pub async fn engines_at(today: NaiveDate) -> Vec<TestApp> {
    engines_with(None, Arc::new(FixedClock(today))).await
}

pub async fn engines_with_fx(fx: Arc<dyn FxSource>) -> Vec<TestApp> {
    engines_with(Some(fx), Arc::new(SystemClock)).await
}

async fn engines_with(fx: Option<Arc<dyn FxSource>>, clock: Arc<dyn Clock>) -> Vec<TestApp> {
    let mut apps = vec![spawn_sqlite_app(fx.clone(), clock.clone()).await];
    match std::env::var(PG_URL_VAR) {
        Ok(admin_url) => apps.push(spawn_postgres_app(&admin_url, fx, clock).await),
        Err(_) => {
            assert!(
                std::env::var(REQUIRE_PG_VAR).as_deref() != Ok("1"),
                "{REQUIRE_PG_VAR}=1 needs {PG_URL_VAR}"
            );
            println!("skipping PostgreSQL: {PG_URL_VAR} not set");
        }
    }
    apps
}

pub async fn get(app: &TestApp, path: &str, token: &str) -> (u16, Value) {
    let response = app
        .client
        .get(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

pub async fn post(app: &TestApp, path: &str, token: &str, body: &Value) -> (u16, Value) {
    let response = app
        .client
        .post(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

pub async fn patch(app: &TestApp, path: &str, token: &str, body: &Value) -> (u16, Value) {
    let response = app
        .client
        .patch(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

pub async fn put(app: &TestApp, path: &str, token: &str, body: &Value) -> (u16, Value) {
    let response = app
        .client
        .put(app.url(&format!("/api/v1{path}")))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

pub async fn created(app: &TestApp, path: &str, token: &str, key: &str, body: &Value) -> Value {
    let (status, mut body) = post(app, path, token, body).await;
    assert_eq!(status, 201, "{} {path}: {body}", app.engine);
    body[key].take()
}

pub fn assert_error(app: &TestApp, (status, body): (u16, Value), expected: u16, code: &str) {
    assert_eq!(status, expected, "{}: {body}", app.engine);
    assert_eq!(body["code"], code, "{}: {body}", app.engine);
}

pub async fn product(app: &TestApp, token: &str, name: &str, serial_tracked: bool) -> String {
    let body =
        json!({ "name": name, "kind": "resale", "unit": "pza", "serial_tracked": serial_tracked });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

pub async fn category_id(app: &TestApp, token: &str, level: &str, name: &str) -> String {
    let (status, body) = get(app, "/categories", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    let found = body["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["level"] == level && c["name"] == name)
        .unwrap();
    found["id"].as_str().unwrap().to_owned()
}

pub async fn account(app: &TestApp, token: &str, name: &str, currency: &str) -> String {
    let body = json!({ "name": name, "kind": "bank", "currency": currency });
    let account = created(app, "/money-accounts", token, "money_account", &body).await;
    account["id"].as_str().unwrap().to_owned()
}

pub fn vat16() -> Value {
    json!({ "rate": { "basis_points": 1600 } })
}

pub fn net(operation: &Value, account: &str) -> i64 {
    operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|line| line["account"] == account)
        .map(|line| line["debit"].as_i64().unwrap() - line["credit"].as_i64().unwrap())
        .sum()
}

pub async fn stock(app: &TestApp, token: &str, id: &str) -> (String, i64) {
    let (_, body) = get(app, "/products", token).await;
    let product = body["products"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap()
        .clone();
    (
        product["on_hand"].as_str().unwrap().to_owned(),
        product["stock_value_base"].as_i64().unwrap(),
    )
}

/// Checks on every day of `from..=to`, and at the end of 2027, that the inventory report adds up
/// to the Inventory account and shows no product with value but no goods, or with less than none.
pub async fn check_inventory_on_every_day(app: &TestApp, from: NaiveDate, to: NaiveDate) {
    let engine = app.engine;
    let account = AccountRef::System(SystemAccount::Inventory);
    let last = NaiveDate::from_ymd_opt(2027, 12, 31).unwrap();
    let days = from.iter_days().take_while(|on| *on <= to).chain([last]);
    let mut reader = app.store().read_snapshot().await.unwrap();
    for on in days {
        let rows = reader.stock_at(on).await.unwrap();
        let total: i64 = rows.iter().map(|row| row.value_base).sum();
        let booked = app.store().account_balance(&account, on).await.unwrap();
        assert_eq!(total, booked, "{engine}: {on}");
        for row in rows {
            assert!(row.value_base >= 0, "{engine}: {on}: {row:?}");
            assert!(row.on_hand.is_positive(), "{engine}: {on}: {row:?}");
        }
    }
}

pub async fn operations(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/operations", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operations"].as_array().unwrap().clone()
}

pub fn operation_id(operation: &Value) -> Uuid {
    Uuid::parse_str(operation["id"].as_str().unwrap()).unwrap()
}

pub async fn status_of(app: &TestApp, token: &str, operation: &Value) -> String {
    let id = operation["id"].as_str().unwrap();
    let (status, body) = get(app, &format!("/operations/{id}"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operation"]["status"].as_str().unwrap().to_owned()
}

pub async fn cancel(app: &TestApp, token: &str, operation: &Value, date: &str) -> (u16, Value) {
    let id = operation["id"].as_str().unwrap();
    let path = format!("/operations/{id}/cancel");
    post(app, &path, token, &json!({ "date": date })).await
}

pub async fn cancelled(app: &TestApp, token: &str, operation: &Value, date: &str) -> Value {
    let (status, mut body) = cancel(app, token, operation, date).await;
    assert_eq!(status, 201, "{}: {body}", app.engine);
    assert_eq!(body["warnings"], json!([]));
    let cancellation = body["operation"].take();
    assert_eq!(cancellation["kind"], "cancellation");
    assert_eq!(cancellation["cancels_id"], operation["id"]);
    assert_eq!(cancellation["related_id"], Value::Null);
    assert_eq!(cancellation["status"], "active");
    assert_eq!(cancellation["lines"], json!([]));
    assert_eq!(cancellation["settlements"], json!([]));
    assert_reverses(operation, &cancellation);
    assert_eq!(status_of(app, token, operation).await, "cancelled");
    cancellation
}

pub fn assert_reverses(original: &Value, cancellation: &Value) {
    let entry = &cancellation["entry"];
    assert_eq!(entry["reverses"], original["entry"]["id"]);
    assert_eq!(entry["date"], cancellation["date"]);
    let before = original["entry"]["lines"].as_array().unwrap();
    let after = entry["lines"].as_array().unwrap();
    assert_eq!(before.len(), after.len());
    for (x, y) in before.iter().zip(after) {
        assert_eq!(x["account"], y["account"]);
        assert_eq!(x["money_account_id"], y["money_account_id"]);
        assert_eq!(x["category_id"], y["category_id"]);
        assert_eq!(x["debit"], y["credit"]);
        assert_eq!(x["credit"], y["debit"]);
    }
    let sum = |side: &str| -> i64 { after.iter().map(|line| line[side].as_i64().unwrap()).sum() };
    assert_eq!(sum("debit"), sum("credit"));
}

pub async fn consumptions(app: &TestApp, operation: &Value) -> Vec<(i32, String, i64)> {
    let mut tx = app.store().begin().await.unwrap();
    tx.consumptions_for_operation(operation_id(operation))
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.line_no, row.quantity.to_string(), row.cost))
        .collect()
}

pub async fn serial_movements(app: &TestApp, operation: &Value) -> Vec<(i32, String, i64)> {
    let mut tx = app.store().begin().await.unwrap();
    tx.serial_movements_for_operation(operation_id(operation))
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.line_no, row.direction.key().to_owned(), row.cost))
        .collect()
}

pub async fn serial_statuses(
    app: &TestApp,
    token: &str,
    product_id: &str,
) -> Vec<(String, String)> {
    let (status, body) = get(app, &format!("/products/{product_id}/serials"), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["serials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["serial"].as_str().unwrap().to_owned(),
                s["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}
