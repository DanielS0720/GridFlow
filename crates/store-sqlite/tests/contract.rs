use gridflow_store_sqlite::SqliteStore;

#[tokio::test]
async fn sqlite_satisfies_contract() {
    gridflow_store::contract::run_all(|| {
        Box::pin(async { SqliteStore::in_memory().await.unwrap() })
    })
    .await
}
