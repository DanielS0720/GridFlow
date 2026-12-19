//! Reading a whole SQLite database for a move to another engine (spec §9). Nothing here writes.

use gridflow_store::StoreError;
use gridflow_store::transfer::{Cell, SESSIONS_TABLE, TABLES, TableRows};
use sqlx::{AssertSqlSafe, Row, SqliteConnection, TypeInfo, ValueRef};

use crate::{SqliteStore, backend};

/// The highest applied migration, or `None` when the file has never been migrated by GridFlow
/// (it has no migration table).
pub async fn schema_version(store: &SqliteStore) -> Result<Option<i64>, StoreError> {
    let has_table: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(&store.pool)
    .await
    .map_err(backend)?;
    if !has_table {
        return Ok(None);
    }
    let version: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
    )
    .fetch_one(&store.pool)
    .await
    .map_err(backend)?;
    Ok(Some(version))
}

/// Every table of the database, SQLite's own and the migration table excepted, by name.
pub async fn table_names(store: &SqliteStore) -> Result<Vec<String>, StoreError> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
               AND name <> '_sqlx_migrations'
         ORDER BY name",
    )
    .fetch_all(&store.pool)
    .await
    .map_err(backend)
}

/// The columns of `table` in declaration order; empty when the table does not exist.
pub async fn column_names(store: &SqliteStore, table: &str) -> Result<Vec<String>, StoreError> {
    let mut conn = store.pool.acquire().await.map_err(backend)?;
    columns_of(&mut conn, table).await
}

/// The columns of `table` in declaration order, each with its declared type and whether it may
/// hold NULL (SQLite treats a `PRIMARY KEY` column without `NOT NULL` as nullable, except an
/// `INTEGER PRIMARY KEY`).
pub async fn declared_columns(
    store: &SqliteStore,
    table: &str,
) -> Result<Vec<(String, String, bool)>, StoreError> {
    sqlx::query_as(
        "SELECT name, type, \"notnull\" = 0 AND NOT (pk = 1 AND upper(type) = 'INTEGER')
         FROM pragma_table_info(?) ORDER BY cid",
    )
    .bind(table)
    .fetch_all(&store.pool)
    .await
    .map_err(backend)
}

/// The tables `table`'s foreign keys point to, one entry per foreign key.
pub async fn foreign_key_targets(
    store: &SqliteStore,
    table: &str,
) -> Result<Vec<String>, StoreError> {
    sqlx::query_scalar(r#"SELECT "table" FROM pragma_foreign_key_list(?)"#)
        .bind(table)
        .fetch_all(&store.pool)
        .await
        .map_err(backend)
}

/// How many sessions the database holds: they are counted, never copied.
pub async fn count_sessions(store: &SqliteStore) -> Result<u64, StoreError> {
    let sql = format!("SELECT COUNT(*) FROM \"{SESSIONS_TABLE}\"");
    let count: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(&store.pool)
        .await
        .map_err(backend)?;
    u64::try_from(count).map_err(|_| StoreError::Backend("negative row count".to_owned()))
}

async fn columns_of(conn: &mut SqliteConnection, table: &str) -> Result<Vec<String>, StoreError> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(conn)
        .await
        .map_err(backend)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Every row of every table of [`TABLES`], read in one transaction, so the rows are one
/// consistent snapshot even while a server writes to the file. Rows come in `rowid` order, the
/// order they were inserted in, so a row that references its own table comes after the row it
/// points to. Each value keeps the storage class SQLite holds it in.
pub async fn read_all(store: &SqliteStore) -> Result<Vec<TableRows>, StoreError> {
    // A deferred BEGIN fixes the snapshot at the first read, and every read below is in it.
    let mut tx = store.pool.begin_with("BEGIN").await.map_err(backend)?;
    let mut tables = Vec::with_capacity(TABLES.len());
    for &table in TABLES {
        let columns = columns_of(&mut tx, table).await?;
        if columns.is_empty() {
            return Err(StoreError::Backend(format!(
                "the table {table} is missing from the SQLite database"
            )));
        }
        let list = columns
            .iter()
            .map(|column| quoted(column))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT {list} FROM {} ORDER BY rowid", quoted(table));
        let fetched = sqlx::query(AssertSqlSafe(sql))
            .fetch_all(&mut *tx)
            .await
            .map_err(backend)?;
        let mut rows = Vec::with_capacity(fetched.len());
        for row in &fetched {
            let mut cells = Vec::with_capacity(columns.len());
            for (index, column) in columns.iter().enumerate() {
                cells.push(cell(row, index).map_err(|error| {
                    StoreError::Backend(format!("cannot read {table}.{column}: {error}"))
                })?);
            }
            rows.push(cells);
        }
        tables.push(TableRows {
            table,
            columns,
            rows,
        });
    }
    tx.rollback().await.map_err(backend)?;
    Ok(tables)
}

/// The value at `index`, in the storage class SQLite holds it in (not the column's declared
/// type: SQLite lets a column hold any class).
fn cell(row: &sqlx::sqlite::SqliteRow, index: usize) -> Result<Cell, sqlx::Error> {
    let raw = row.try_get_raw(index)?;
    if raw.is_null() {
        return Ok(Cell::Null);
    }
    let class = raw.type_info().name().to_owned();
    match class.as_str() {
        "INTEGER" => Ok(Cell::Integer(row.try_get(index)?)),
        "REAL" => Ok(Cell::Real(row.try_get(index)?)),
        "TEXT" => Ok(Cell::Text(row.try_get(index)?)),
        "BLOB" => Ok(Cell::Blob(row.try_get(index)?)),
        other => Err(sqlx::Error::Decode(
            format!("unexpected storage class {other}").into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LATEST_SCHEMA_VERSION, MIGRATOR};

    #[test]
    fn latest_schema_version_matches_the_migrator() {
        let latest = MIGRATOR
            .iter()
            .filter(|migration| !migration.migration_type.is_down_migration())
            .map(|migration| migration.version)
            .max();
        assert_eq!(latest, Some(LATEST_SCHEMA_VERSION));
    }

    #[tokio::test]
    async fn tables_follow_foreign_keys() {
        let store = SqliteStore::in_memory().await.unwrap();
        let mut expected: Vec<String> = TABLES.iter().map(|table| (*table).to_owned()).collect();
        expected.push(SESSIONS_TABLE.to_owned());
        expected.sort();
        assert_eq!(table_names(&store).await.unwrap(), expected);
        for (position, table) in TABLES.iter().enumerate() {
            for target in foreign_key_targets(&store, table).await.unwrap() {
                let earlier = TABLES[..=position].contains(&target.as_str());
                assert!(
                    earlier,
                    "{table} references {target}, which is not before it"
                );
            }
        }
    }

    #[tokio::test]
    async fn every_storage_class_is_read_as_stored() {
        let store = SqliteStore::in_memory().await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE sample (a, b, c, d, e);
             INSERT INTO sample VALUES (NULL, 7, 1.5, 'text', x'0102');",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let row = sqlx::query("SELECT a, b, c, d, e FROM sample")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let cells: Vec<Cell> = (0..5).map(|index| cell(&row, index).unwrap()).collect();
        assert_eq!(
            cells,
            [
                Cell::Null,
                Cell::Integer(7),
                Cell::Real(1.5),
                Cell::Text("text".to_owned()),
                Cell::Blob(vec![1, 2]),
            ]
        );
    }
}
