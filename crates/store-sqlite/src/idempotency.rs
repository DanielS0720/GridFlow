//! The idempotency keys operations were recorded with.

use gridflow_store::{IdempotencyRecord, StoreError};
use sqlx::SqliteConnection;
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::{backend, corrupt};

/// A plain read: the transaction already holds the database write lock.
pub(crate) async fn claim_key(
    conn: &mut SqliteConnection,
    key: Uuid,
) -> Result<Option<IdempotencyRecord>, StoreError> {
    let row = sqlx::query!(
        r#"SELECT user_id AS "user_id!: Hyphenated", request_hash AS "request_hash!",
                  operation_id AS "operation_id!: Hyphenated", warnings AS "warnings!"
           FROM idempotency_keys WHERE key = ?"#,
        key.hyphenated()
    )
    .fetch_optional(conn)
    .await
    .map_err(backend)?;
    row.map(|row| {
        Ok(IdempotencyRecord {
            key,
            user_id: row.user_id.into_uuid(),
            request_hash: row
                .request_hash
                .try_into()
                .map_err(|_| corrupt("request hash", &key.to_string(), "needs 32 bytes"))?,
            operation_id: row.operation_id.into_uuid(),
            warnings_json: row.warnings,
        })
    })
    .transpose()
}

pub(crate) async fn insert_record(
    conn: &mut SqliteConnection,
    record: &IdempotencyRecord,
) -> Result<(), StoreError> {
    sqlx::query!(
        "INSERT INTO idempotency_keys (key, user_id, request_hash, operation_id, warnings)
         VALUES (?, ?, ?, ?, ?)",
        record.key.hyphenated(),
        record.user_id.hyphenated(),
        &record.request_hash[..],
        record.operation_id.hyphenated(),
        record.warnings_json
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    Ok(())
}
