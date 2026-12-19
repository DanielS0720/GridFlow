use sqlx::{AssertSqlSafe, Connection, PgConnection};
use url::Url;
use uuid::Uuid;

const PG_URL_VAR: &str = "GRIDFLOW_TEST_PG_URL";
const REQUIRE_PG_VAR: &str = "GRIDFLOW_REQUIRE_PG";

pub struct PgTestDatabase {
    pub url: String,
    admin_url: String,
    name: String,
}

pub async fn fresh_pg_database() -> Option<PgTestDatabase> {
    let admin_url = match std::env::var(PG_URL_VAR) {
        Ok(admin_url) => admin_url,
        Err(_) => {
            assert!(
                std::env::var(REQUIRE_PG_VAR).as_deref() != Ok("1"),
                "{REQUIRE_PG_VAR}=1 needs {PG_URL_VAR}"
            );
            println!("skipping PostgreSQL: {PG_URL_VAR} not set");
            return None;
        }
    };
    let name = format!("gridflow_desktop_test_{}", Uuid::now_v7().simple());
    let mut admin = PgConnection::connect(&admin_url)
        .await
        .expect("connect to GRIDFLOW_TEST_PG_URL");
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
        .execute(&mut admin)
        .await
        .expect("create the test database");
    admin.close().await.expect("close the admin connection");
    let mut url = Url::parse(&admin_url).expect("GRIDFLOW_TEST_PG_URL is a URL");
    url.set_path(&name);
    Some(PgTestDatabase {
        url: url.to_string(),
        admin_url,
        name,
    })
}

impl Drop for PgTestDatabase {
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
