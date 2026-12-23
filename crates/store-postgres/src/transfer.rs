//! Receiving a whole business from SQLite (spec §9): checking the target, copying every row in
//! one transaction with no conversion that could change a value, and reading it back.

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use gridflow_store::StoreError;
use gridflow_store::transfer::{
    Cell, DATE_TEXT_FORMAT, SESSIONS_TABLE, TABLES, TIMESTAMP_TEXT_FORMAT, TableRows,
};
use sqlx::migrate::MigrateError;
use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::query_builder::Separated;
use sqlx::{AssertSqlSafe, Connection, PgConnection, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::{PgStore, apply_migrations};

/// The [`StoreError::Conflict`] code of [`copy_all`] when the target is no longer empty once its
/// tables are locked.
pub const TARGET_NOT_EMPTY: &str = "target_not_empty";

/// The [`StoreError::Conflict`] code of a step of the move that waited 10 s for a lock that another
/// program holds.
pub const TARGET_IN_USE: &str = "target_in_use";

/// How long each statement of a move waits for a lock on the target, as PostgreSQL reads it. Only
/// the connections that this module opens have it, never those of a running server.
const LOCK_TIMEOUT: &str = "SET lock_timeout = '10s'";

/// The SQLSTATE of a statement that waited longer than `lock_timeout`.
const LOCK_NOT_AVAILABLE: &str = "55P03";

fn backend(error: sqlx::Error) -> StoreError {
    let mut cause = &error;
    if let sqlx::Error::Migrate(migration) = cause
        && let MigrateError::Execute(inner) | MigrateError::ExecuteMigration(inner, _) =
            &**migration
    {
        cause = inner;
    }
    let code = cause.as_database_error().and_then(|error| error.code());
    if code.as_deref() == Some(LOCK_NOT_AVAILABLE) {
        return StoreError::Conflict(TARGET_IN_USE);
    }
    crate::backend(error)
}

/// The most bind parameters one `INSERT` carries; PostgreSQL's limit is 65 535.
const MAX_BIND_PARAMETERS: usize = 60_000;

/// What a target database holds before a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    /// No GridFlow schema and no table at all.
    Fresh,
    /// A GridFlow schema without a single row of business data or sessions.
    EmptyGridFlow,
    /// Anything else: a GridFlow business, sessions, or tables of something else.
    NotEmpty,
}

/// What the database at `url` holds, read over a plain connection that runs no migration and
/// writes nothing.
pub async fn probe(url: &str) -> Result<TargetState, StoreError> {
    let mut conn = PgConnection::connect(url).await.map_err(backend)?;
    sqlx::query(LOCK_TIMEOUT)
        .execute(&mut conn)
        .await
        .map_err(backend)?;
    let state = probe_on(&mut conn).await;
    conn.close().await.map_err(backend)?;
    state
}

/// Opens the target of a move, which [`probe`] found to be new or empty, and applies the embedded
/// migrations. Unlike [`PgStore::connect`], its connections do not wait for a lock longer than
/// 10 s: then they fail with [`StoreError::Conflict`]`(`[`TARGET_IN_USE`]`)`.
pub async fn connect(url: &str) -> Result<PgStore, StoreError> {
    let pool = PgPoolOptions::new()
        .after_connect(|conn, _| {
            Box::pin(async move { sqlx::query(LOCK_TIMEOUT).execute(conn).await.map(drop) })
        })
        .connect(url)
        .await
        .map_err(backend)?;
    apply_migrations(&pool).await.map_err(backend)?;
    Ok(PgStore { pool })
}

async fn probe_on(conn: &mut PgConnection) -> Result<TargetState, StoreError> {
    let migrated: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(&mut *conn)
        .await
        .map_err(backend)?;
    if !migrated {
        let any_table: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM information_schema.tables
                            WHERE table_schema = current_schema())",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(backend)?;
        return Ok(if any_table {
            TargetState::NotEmpty
        } else {
            TargetState::Fresh
        });
    }
    for table in TABLES.iter().copied().chain([SESSIONS_TABLE]) {
        let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(table)
            .fetch_one(&mut *conn)
            .await
            .map_err(backend)?;
        if !exists {
            continue;
        }
        let sql = format!("SELECT EXISTS (SELECT 1 FROM {})", quoted(table));
        let has_rows: bool = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(&mut *conn)
            .await
            .map_err(backend)?;
        if has_rows {
            return Ok(TargetState::NotEmpty);
        }
    }
    Ok(TargetState::EmptyGridFlow)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Every table of the schema, the migration table excepted, by name.
pub async fn table_names(store: &PgStore) -> Result<Vec<String>, StoreError> {
    sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
               AND table_name <> '_sqlx_migrations'
         ORDER BY table_name",
    )
    .fetch_all(&store.pool)
    .await
    .map_err(backend)
}

/// The tables `table`'s foreign keys point to, one entry per foreign key.
pub async fn foreign_key_targets(store: &PgStore, table: &str) -> Result<Vec<String>, StoreError> {
    sqlx::query_scalar(
        "SELECT confrelid::regclass::text FROM pg_constraint
         WHERE contype = 'f' AND conrelid = to_regclass($1)",
    )
    .bind(table)
    .fetch_all(&store.pool)
    .await
    .map_err(backend)
}

/// The columns of `table` with their `information_schema` data type (`uuid`, `bigint`,
/// `timestamp with time zone`, ...), in declaration order; empty when the table does not exist.
pub async fn column_types(
    store: &PgStore,
    table: &str,
) -> Result<Vec<(String, String)>, StoreError> {
    let mut conn = store.pool.acquire().await.map_err(backend)?;
    Ok(columns_of(&mut conn, table)
        .await?
        .into_iter()
        .map(|column| (column.name, column.data_type))
        .collect())
}

struct Column {
    name: String,
    data_type: String,
    nullable: bool,
}

async fn columns_of(conn: &mut PgConnection, table: &str) -> Result<Vec<Column>, StoreError> {
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT column_name::text, data_type::text, is_nullable::text = 'YES'
         FROM information_schema.columns
         WHERE table_schema = current_schema() AND table_name = $1
         ORDER BY ordinal_position",
    )
    .bind(table)
    .fetch_all(conn)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|(name, data_type, nullable)| Column {
            name,
            data_type,
            nullable,
        })
        .collect())
}

/// A value ready to be bound to a column of its PostgreSQL type; `None` is that type's NULL.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Uuid(Option<Uuid>),
    Timestamp(Option<DateTime<Utc>>),
    Date(Option<NaiveDate>),
    Bool(Option<bool>),
    BigInt(Option<i64>),
    Int(Option<i32>),
    Text(Option<String>),
    Bytes(Option<Vec<u8>>),
}

impl Value {
    fn null(data_type: &str) -> Option<Value> {
        Some(match data_type {
            "uuid" => Value::Uuid(None),
            "timestamp with time zone" => Value::Timestamp(None),
            "date" => Value::Date(None),
            "boolean" => Value::Bool(None),
            "bigint" => Value::BigInt(None),
            "integer" => Value::Int(None),
            "text" => Value::Text(None),
            "bytea" => Value::Bytes(None),
            _ => return None,
        })
    }

    fn bind(self, separated: &mut Separated<'_, Postgres, &'static str>) {
        match self {
            Value::Uuid(value) => separated.push_bind(value),
            Value::Timestamp(value) => separated.push_bind(value),
            Value::Date(value) => separated.push_bind(value),
            Value::Bool(value) => separated.push_bind(value),
            Value::BigInt(value) => separated.push_bind(value),
            Value::Int(value) => separated.push_bind(value),
            Value::Text(value) => separated.push_bind(value),
            Value::Bytes(value) => separated.push_bind(value),
        };
    }
}

/// `cell` as a value of the PostgreSQL column `table.column` of type `data_type`, or
/// [`StoreError::Invalid`] when it cannot be stored there exactly: every accepted value reads
/// back as the very same SQLite value.
pub(crate) fn convert(
    table: &str,
    column: &str,
    data_type: &str,
    nullable: bool,
    cell: &Cell,
) -> Result<Value, StoreError> {
    let refuse = || {
        StoreError::Invalid(format!(
            "cannot copy {table}.{column} exactly: {} into a {data_type} column",
            cell.describe()
        ))
    };
    if matches!(cell, Cell::Null) {
        return match Value::null(data_type) {
            Some(value) if nullable => Ok(value),
            _ => Err(refuse()),
        };
    }
    let value = match (data_type, cell) {
        ("uuid", Cell::Text(text)) => {
            let id = Uuid::parse_str(text).map_err(|_| refuse())?;
            (id.hyphenated().to_string() == *text)
                .then_some(Value::Uuid(Some(id)))
                .ok_or_else(refuse)?
        }
        ("timestamp with time zone", Cell::Text(text)) => {
            let at = NaiveDateTime::parse_from_str(text, TIMESTAMP_TEXT_FORMAT)
                .map_err(|_| refuse())?
                .and_utc();
            (at.format(TIMESTAMP_TEXT_FORMAT).to_string() == *text)
                .then_some(Value::Timestamp(Some(at)))
                .ok_or_else(refuse)?
        }
        ("date", Cell::Text(text)) => {
            let date = NaiveDate::parse_from_str(text, DATE_TEXT_FORMAT).map_err(|_| refuse())?;
            (date.format(DATE_TEXT_FORMAT).to_string() == *text)
                .then_some(Value::Date(Some(date)))
                .ok_or_else(refuse)?
        }
        ("boolean", Cell::Integer(0)) => Value::Bool(Some(false)),
        ("boolean", Cell::Integer(1)) => Value::Bool(Some(true)),
        ("bigint", Cell::Integer(number)) => Value::BigInt(Some(*number)),
        ("integer", Cell::Integer(number)) => {
            Value::Int(Some(i32::try_from(*number).map_err(|_| refuse())?))
        }
        // PostgreSQL text cannot hold a NUL character.
        ("text", Cell::Text(text)) if !text.contains('\0') => Value::Text(Some(text.clone())),
        ("bytea", Cell::Blob(bytes)) => Value::Bytes(Some(bytes.clone())),
        _ => return Err(refuse()),
    };
    Ok(value)
}

/// Inserts every row of `tables`, in their order, in one transaction: all of them are committed
/// or none is. Each value goes through [`convert`] by the target column's type, so a value that
/// cannot be stored exactly fails the whole copy with [`StoreError::Invalid`]. `progress` is
/// called after each table with its name and row count.
///
/// The copy first locks every GridFlow table against writes for the rest of the transaction and
/// checks, under that lock, that the target holds no row (see [`probe`]): a writer that got in
/// after an earlier check makes the copy fail with [`StoreError::Conflict`]`(`[`TARGET_NOT_EMPTY`]`)`
/// before anything is inserted.
///
/// The schema must have no sequence: every GridFlow id is a UUID, and a sequence would have to
/// be moved past the copied values, which this copy does not do. One is refused as
/// [`StoreError::Invalid`] before anything is committed.
pub async fn copy_all(
    store: &PgStore,
    tables: &[TableRows],
    progress: &(dyn Fn(&'static str, usize) + Send + Sync),
) -> Result<(), StoreError> {
    let mut tx = store.pool.begin().await.map_err(backend)?;
    let locked = TABLES
        .iter()
        .copied()
        .chain([SESSIONS_TABLE])
        .map(quoted)
        .collect::<Vec<_>>()
        .join(", ");
    sqlx::query(AssertSqlSafe(format!(
        "LOCK TABLE {locked} IN EXCLUSIVE MODE"
    )))
    .execute(&mut *tx)
    .await
    .map_err(backend)?;
    if probe_on(&mut tx).await? != TargetState::EmptyGridFlow {
        return Err(StoreError::Conflict(TARGET_NOT_EMPTY));
    }
    for table in tables {
        copy_table(&mut tx, table).await?;
        progress(table.table, table.rows.len());
    }
    let sequences: Vec<String> = sqlx::query_scalar(
        "SELECT sequence_name::text FROM information_schema.sequences
         WHERE sequence_schema = current_schema() ORDER BY sequence_name",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(backend)?;
    if !sequences.is_empty() {
        return Err(StoreError::Invalid(format!(
            "cannot copy exactly: the schema has the sequence {}, which this copy does not move",
            sequences.join(", ")
        )));
    }
    tx.commit().await.map_err(backend)
}

async fn copy_table(conn: &mut PgConnection, table: &TableRows) -> Result<(), StoreError> {
    let target = columns_of(conn, table.table).await?;
    let mut columns = Vec::with_capacity(table.columns.len());
    for name in &table.columns {
        let column = target
            .iter()
            .find(|column| column.name == *name)
            .ok_or_else(|| {
                StoreError::Invalid(format!(
                    "cannot copy {}.{name} exactly: PostgreSQL has no such column",
                    table.table
                ))
            })?;
        columns.push(column);
    }
    let mut values = Vec::with_capacity(table.rows.len());
    for row in &table.rows {
        let mut converted = Vec::with_capacity(columns.len());
        for (column, cell) in columns.iter().zip(row) {
            converted.push(convert(
                table.table,
                &column.name,
                &column.data_type,
                column.nullable,
                cell,
            )?);
        }
        values.push(converted);
    }
    if columns.is_empty() {
        return Ok(());
    }
    let list = columns
        .iter()
        .map(|column| quoted(&column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let per_insert = (MAX_BIND_PARAMETERS / columns.len()).max(1);
    let mut values = values.into_iter().peekable();
    while values.peek().is_some() {
        let batch: Vec<Vec<Value>> = values.by_ref().take(per_insert).collect();
        let mut insert =
            QueryBuilder::<Postgres>::new(format!("INSERT INTO {} ({list}) ", quoted(table.table)));
        insert.push_values(batch, |mut separated, row| {
            for value in row {
                value.bind(&mut separated);
            }
        });
        insert.build().execute(&mut *conn).await.map_err(backend)?;
    }
    Ok(())
}

/// Every row of every table of [`TABLES`], read in one read-only snapshot and written back in
/// the SQLite representation (UUIDs hyphenated in lower case, timestamps and dates as GridFlow's
/// SQLite store writes them, booleans as 0 and 1), ordered by primary key (by every column for a
/// table without one). For comparing a copy with its source.
pub async fn read_all(store: &PgStore) -> Result<Vec<TableRows>, StoreError> {
    let mut tx = store.pool.begin().await.map_err(backend)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
    let mut tables = Vec::with_capacity(TABLES.len());
    for &table in TABLES {
        let columns = columns_of(&mut tx, table).await?;
        if columns.is_empty() {
            return Err(StoreError::Backend(format!(
                "the table {table} is missing from the PostgreSQL database"
            )));
        }
        let mut order: Vec<String> = sqlx::query_scalar(
            "SELECT a.attname::text FROM pg_index i
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY (i.indkey)
             WHERE i.indrelid = to_regclass($1) AND i.indisprimary
             ORDER BY array_position(i.indkey::int2[], a.attnum)",
        )
        .bind(table)
        .fetch_all(&mut *tx)
        .await
        .map_err(backend)?;
        if order.is_empty() {
            order = columns.iter().map(|column| column.name.clone()).collect();
        }
        let list = columns
            .iter()
            .map(|column| quoted(&column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let order = order
            .iter()
            .map(|column| quoted(column))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT {list} FROM {} ORDER BY {order}", quoted(table));
        let fetched = sqlx::query(AssertSqlSafe(sql))
            .fetch_all(&mut *tx)
            .await
            .map_err(backend)?;
        let mut rows = Vec::with_capacity(fetched.len());
        for row in &fetched {
            let mut cells = Vec::with_capacity(columns.len());
            for (index, column) in columns.iter().enumerate() {
                cells.push(cell(row, index, &column.data_type).map_err(|error| {
                    StoreError::Backend(format!("cannot read {table}.{}: {error}", column.name))
                })?);
            }
            rows.push(cells);
        }
        tables.push(TableRows {
            table,
            columns: columns.into_iter().map(|column| column.name).collect(),
            rows,
        });
    }
    tx.rollback().await.map_err(backend)?;
    Ok(tables)
}

fn cell(row: &PgRow, index: usize, data_type: &str) -> Result<Cell, sqlx::Error> {
    fn or_null<T>(value: Option<T>, to_cell: impl FnOnce(T) -> Cell) -> Cell {
        value.map_or(Cell::Null, to_cell)
    }
    Ok(match data_type {
        "uuid" => or_null(row.try_get::<Option<Uuid>, _>(index)?, |id| {
            Cell::Text(id.hyphenated().to_string())
        }),
        "timestamp with time zone" => {
            or_null(row.try_get::<Option<DateTime<Utc>>, _>(index)?, |at| {
                Cell::Text(at.format(TIMESTAMP_TEXT_FORMAT).to_string())
            })
        }
        "date" => or_null(row.try_get::<Option<NaiveDate>, _>(index)?, |date| {
            Cell::Text(date.format(DATE_TEXT_FORMAT).to_string())
        }),
        "boolean" => or_null(row.try_get::<Option<bool>, _>(index)?, |flag| {
            Cell::Integer(i64::from(flag))
        }),
        "bigint" => or_null(row.try_get::<Option<i64>, _>(index)?, Cell::Integer),
        "integer" => or_null(row.try_get::<Option<i32>, _>(index)?, |number| {
            Cell::Integer(i64::from(number))
        }),
        "text" => or_null(row.try_get::<Option<String>, _>(index)?, Cell::Text),
        "bytea" => or_null(row.try_get::<Option<Vec<u8>>, _>(index)?, Cell::Blob),
        other => {
            return Err(sqlx::Error::Decode(
                format!("unexpected column type {other}").into(),
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Cell {
        Cell::Text(value.to_owned())
    }

    fn ok(data_type: &str, cell: Cell) -> Value {
        convert("t", "c", data_type, true, &cell).unwrap()
    }

    fn refused(data_type: &str, nullable: bool, cell: Cell) -> String {
        match convert("t", "c", data_type, nullable, &cell) {
            Err(StoreError::Invalid(message)) => message,
            other => panic!("{data_type} {cell:?}: {other:?}"),
        }
    }

    #[test]
    fn cells_convert_exactly() {
        let id = Uuid::parse_str("0190f5c2-7b6e-7c3a-9d2e-4b1a2c3d4e5f").unwrap();
        assert_eq!(
            ok("uuid", text("0190f5c2-7b6e-7c3a-9d2e-4b1a2c3d4e5f")),
            Value::Uuid(Some(id))
        );
        let at = NaiveDate::from_ymd_opt(2027, 3, 5)
            .unwrap()
            .and_hms_micro_opt(14, 7, 9, 120_034)
            .unwrap()
            .and_utc();
        assert_eq!(
            ok(
                "timestamp with time zone",
                text("2027-03-05T14:07:09.120034Z")
            ),
            Value::Timestamp(Some(at))
        );
        assert_eq!(
            ok("date", text("2027-03-05")),
            Value::Date(Some(NaiveDate::from_ymd_opt(2027, 3, 5).unwrap()))
        );
        assert_eq!(ok("boolean", Cell::Integer(0)), Value::Bool(Some(false)));
        assert_eq!(ok("boolean", Cell::Integer(1)), Value::Bool(Some(true)));
        assert_eq!(
            ok("bigint", Cell::Integer(i64::MAX)),
            Value::BigInt(Some(i64::MAX))
        );
        assert_eq!(
            ok("bigint", Cell::Integer(i64::MIN)),
            Value::BigInt(Some(i64::MIN))
        );
        assert_eq!(
            ok("integer", Cell::Integer(i64::from(i32::MIN))),
            Value::Int(Some(i32::MIN))
        );
        assert_eq!(ok("text", text("Año ñ")), Value::Text(Some("Año ñ".into())));
        assert_eq!(
            ok("bytea", Cell::Blob(vec![0, 255])),
            Value::Bytes(Some(vec![0, 255]))
        );
        for data_type in [
            "uuid",
            "timestamp with time zone",
            "date",
            "boolean",
            "bigint",
            "integer",
            "text",
            "bytea",
        ] {
            assert_eq!(ok(data_type, Cell::Null), Value::null(data_type).unwrap());
        }
        refused("bigint", true, Cell::Real(1.0));
        refused("bigint", true, text("12a"));
        refused("integer", true, Cell::Integer(i64::MAX));
    }

    #[test]
    fn inexact_cells_are_refused() {
        let message = refused("bigint", true, Cell::Real(1.5));
        assert_eq!(
            message,
            "cannot copy t.c exactly: REAL 1.5 into a bigint column"
        );
        refused("bigint", true, text("12a"));
        refused("bigint", true, text("12"));
        refused("integer", true, Cell::Integer(i64::MAX));
        refused("integer", true, Cell::Integer(i64::from(i32::MAX) + 1));
        refused("boolean", true, Cell::Integer(2));
        refused("uuid", true, text("0190F5C2-7B6E-7C3A-9D2E-4B1A2C3D4E5F"));
        refused("uuid", true, text("0190f5c27b6e7c3a9d2e4b1a2c3d4e5f"));
        refused("uuid", true, text("not a uuid"));
        refused(
            "timestamp with time zone",
            true,
            text("2027-03-05T14:07:09Z"),
        );
        refused(
            "timestamp with time zone",
            true,
            text("2027-03-05 14:07:09"),
        );
        refused("date", true, text("2027-3-5"));
        refused("date", true, text("2027-02-30"));
        refused("text", true, Cell::Integer(5));
        refused("text", true, text("nul\0inside"));
        refused("text", true, Cell::Blob(vec![1]));
        refused("bytea", true, text("bytes"));
        refused("bigint", false, Cell::Null);
        refused("numeric", true, Cell::Integer(1));
        refused("double precision", true, Cell::Real(1.0));
    }
}
