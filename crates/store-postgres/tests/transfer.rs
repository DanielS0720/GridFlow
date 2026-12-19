use gridflow_store::transfer::{SESSIONS_TABLE, TABLES};
use gridflow_store_postgres::PgStore;
use gridflow_store_postgres::transfer::{
    TargetState, column_types, foreign_key_targets, probe, table_names,
};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use url::Url;
use uuid::Uuid;

const URL_VAR: &str = "GRIDFLOW_TEST_PG_URL";

fn admin_url() -> Option<String> {
    match std::env::var(URL_VAR) {
        Ok(url) => Some(url),
        Err(_) => {
            assert!(
                std::env::var("CI").as_deref() != Ok("true")
                    && std::env::var("GRIDFLOW_REQUIRE_PG").as_deref() != Ok("1"),
                "{URL_VAR} must be set when CI=true or GRIDFLOW_REQUIRE_PG=1"
            );
            println!("skipping: {URL_VAR} not set");
            None
        }
    }
}

async fn admin(admin_url: &str, sql: String) {
    let mut admin = PgConnection::connect(admin_url).await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
}

#[tokio::test]
async fn tables_follow_foreign_keys() {
    let Some(admin_url) = admin_url() else {
        return;
    };
    let name = format!("gridflow_test_{}", Uuid::now_v7().simple());
    admin(&admin_url, format!("CREATE DATABASE \"{name}\"")).await;
    let mut url = Url::parse(&admin_url).unwrap();
    url.set_path(&name);
    let url = url.to_string();

    assert_eq!(probe(&url).await.unwrap(), TargetState::Fresh);
    let store = PgStore::connect(&url).await.unwrap();
    assert_eq!(probe(&url).await.unwrap(), TargetState::EmptyGridFlow);

    let mut expected: Vec<String> = TABLES.iter().map(|table| (*table).to_owned()).collect();
    expected.push(SESSIONS_TABLE.to_owned());
    expected.sort();
    assert_eq!(table_names(&store).await.unwrap(), expected);
    for (position, table) in TABLES.iter().enumerate() {
        assert!(!column_types(&store, table).await.unwrap().is_empty());
        for target in foreign_key_targets(&store, table).await.unwrap() {
            let earlier = TABLES[..=position].contains(&target.as_str());
            assert!(
                earlier,
                "{table} references {target}, which is not before it"
            );
        }
    }
    drop(store);
    admin(
        &admin_url,
        format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
    )
    .await;
}
