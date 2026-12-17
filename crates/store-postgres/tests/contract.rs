use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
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

async fn fresh_store(admin_url: &str, created: &Mutex<Vec<String>>) -> PgStore {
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
    PgStore::connect(url.as_str())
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
