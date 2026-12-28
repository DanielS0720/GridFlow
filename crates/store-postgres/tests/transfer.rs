use gridflow_core::Currency;
use gridflow_store::transfer::{SESSIONS_TABLE, TABLES};
use gridflow_store::{BusinessSettings, NewUser, Role, Store, StoreError};
use gridflow_store_postgres::transfer::{
    TARGET_NOT_EMPTY, TargetState, column_types, copy_all, foreign_key_targets, probe, read_all,
    table_names,
};
use gridflow_store_postgres::{LOCK_TIMED_OUT, PgStore};
use gridflow_store_sqlite::SqliteStore;
use gridflow_store_sqlite::transfer::declared_columns;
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

struct Database {
    admin_url: String,
    name: String,
    url: String,
}

impl Database {
    async fn create(admin_url: &str) -> Database {
        let name = format!("gridflow_test_{}", Uuid::now_v7().simple());
        admin(admin_url, format!("CREATE DATABASE \"{name}\"")).await;
        let mut url = Url::parse(admin_url).unwrap();
        url.set_path(&name);
        Database {
            admin_url: admin_url.to_owned(),
            name,
            url: url.to_string(),
        }
    }

    async fn drop(self) {
        admin(
            &self.admin_url,
            format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", self.name),
        )
        .await;
    }
}

#[tokio::test]
async fn tables_follow_foreign_keys() {
    let Some(admin_url) = admin_url() else {
        return;
    };
    let database = Database::create(&admin_url).await;
    let url = database.url.clone();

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
    database.drop().await;
}

fn exact_pair(declared: &str, data_type: &str) -> bool {
    let targets: &[&str] = match declared {
        "TEXT" => &["uuid", "timestamp with time zone", "date", "text"],
        "INTEGER" => &["bigint", "integer", "boolean"],
        "BLOB" => &["bytea"],
        _ => &[],
    };
    targets.contains(&data_type)
}

#[tokio::test]
async fn every_column_type_has_an_exact_pair() {
    let Some(admin_url) = admin_url() else {
        return;
    };
    let database = Database::create(&admin_url).await;
    let store = PgStore::connect(&database.url).await.unwrap();
    let sqlite = SqliteStore::in_memory().await.unwrap();
    let mut nullable_in_postgres = Vec::new();
    for table in TABLES {
        let declared = declared_columns(&sqlite, table).await.unwrap();
        let mut targets = column_types(&store, table).await.unwrap();
        let mut sqlite_names: Vec<&str> =
            declared.iter().map(|(name, _, _)| name.as_str()).collect();
        sqlite_names.sort_unstable();
        targets.sort();
        let pg_names: Vec<&str> = targets.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(sqlite_names, pg_names, "{table}");
        for (name, declared_type, sqlite_nullable) in &declared {
            let (_, data_type) = targets.iter().find(|(column, _)| column == name).unwrap();
            assert!(
                exact_pair(&declared_type.to_uppercase(), data_type),
                "{table}.{name}: SQLite {declared_type} has no exact pair in PostgreSQL {data_type}"
            );
            if *sqlite_nullable {
                nullable_in_postgres.push(format!("{table}.{name}"));
            }
        }
    }
    let mut conn = PgConnection::connect(&database.url).await.unwrap();
    for column in &nullable_in_postgres {
        let (table, name) = column.split_once('.').unwrap();
        let nullable: bool = sqlx::query_scalar(
            "SELECT is_nullable::text = 'YES' FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = $1 AND column_name = $2",
        )
        .bind(table)
        .bind(name)
        .fetch_one(&mut conn)
        .await
        .unwrap();
        assert!(
            nullable,
            "{column} may be NULL in SQLite but not in PostgreSQL"
        );
    }
    conn.close().await.unwrap();
    drop(store);
    database.drop().await;
}

#[tokio::test]
async fn copy_refuses_a_target_that_is_no_longer_empty() {
    let Some(admin_url) = admin_url() else {
        return;
    };
    let database = Database::create(&admin_url).await;
    let store = PgStore::connect(&database.url).await.unwrap();
    let rows = read_all(&store).await.unwrap();
    store
        .initialize(
            BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
            NewUser {
                username: "daniel".to_owned(),
                display_name: "Daniel".to_owned(),
                password_hash: "not a real hash".to_owned(),
                role: Role::Owner,
            },
            Vec::new(),
        )
        .await
        .unwrap();

    let outcome = copy_all(&store, &rows, &|_, _| {}).await;

    assert_eq!(outcome, Err(StoreError::Conflict(TARGET_NOT_EMPTY)));
    assert_eq!(probe(&database.url).await.unwrap(), TargetState::NotEmpty);
    drop(store);
    database.drop().await;
}

#[tokio::test]
async fn a_read_that_waits_too_long_for_a_lock_says_so() {
    let Some(admin_url) = admin_url() else {
        return;
    };
    let database = Database::create(&admin_url).await;
    PgStore::connect(&database.url).await.unwrap().close().await;
    let mut url = Url::parse(&database.url).unwrap();
    url.query_pairs_mut()
        .append_pair("options", "-c lock_timeout=200ms");
    let store = PgStore::connect(url.as_str()).await.unwrap();
    let mut other = PgConnection::connect(&database.url).await.unwrap();
    sqlx::raw_sql("BEGIN; LOCK TABLE settings IN ACCESS EXCLUSIVE MODE")
        .execute(&mut other)
        .await
        .unwrap();
    let Err(StoreError::Backend(detail)) = store.settings().await else {
        panic!("the table is locked");
    };
    assert!(detail.starts_with(LOCK_TIMED_OUT), "{detail}");
    other.close().await.unwrap();
    store.close().await;
    database.drop().await;
}
