//! The idempotency keys operations were recorded with.

use gridflow_store::{IdempotencyRecord, StoreError};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{backend, corrupt};

/// The number that stands for a key in PostgreSQL's advisory locks, which take 64 bits. Two keys
/// that share it only wait for each other: the record is looked up by the whole key.
fn lock_number(key: Uuid) -> i64 {
    let (high, low) = key.as_u64_pair();
    (high ^ low) as i64
}

/// Takes the key's lock and then reads its record. They are two statements on purpose: at READ
/// COMMITTED each statement sees what was committed before it started, so the read sees what the
/// transaction this one waited for wrote.
pub(crate) async fn claim_key(
    conn: &mut PgConnection,
    key: Uuid,
) -> Result<Option<IdempotencyRecord>, StoreError> {
    sqlx::query!("SELECT pg_advisory_xact_lock($1)", lock_number(key))
        .execute(&mut *conn)
        .await
        .map_err(backend)?;
    let row = sqlx::query!(
        "SELECT user_id, request_hash, operation_id, warnings
         FROM idempotency_keys WHERE key = $1",
        key
    )
    .fetch_optional(conn)
    .await
    .map_err(backend)?;
    row.map(|row| {
        Ok(IdempotencyRecord {
            key,
            user_id: row.user_id,
            request_hash: row
                .request_hash
                .try_into()
                .map_err(|_| corrupt("request hash", &key.to_string(), "needs 32 bytes"))?,
            operation_id: row.operation_id,
            warnings_json: row.warnings,
        })
    })
    .transpose()
}

pub(crate) async fn insert_record(
    conn: &mut PgConnection,
    record: &IdempotencyRecord,
) -> Result<(), StoreError> {
    sqlx::query!(
        "INSERT INTO idempotency_keys (key, user_id, request_hash, operation_id, warnings)
         VALUES ($1, $2, $3, $4, $5)",
        record.key,
        record.user_id,
        &record.request_hash[..],
        record.operation_id,
        record.warnings_json
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    Ok(())
}
