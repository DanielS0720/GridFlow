//! Idempotent recording (spec §18, point 50): a request sent again with the same key gets the
//! operation it already recorded instead of recording another.
//!
//! The key is claimed by [`PostingContext::begin`](super::PostingContext::begin) before anything
//! else is read or locked, so no rule about the current state (stock, closed periods, the status
//! of a document) can refuse a retry whose operation is already recorded.
//! [`PostingContext::finish`](super::PostingContext::finish) stores the record in the same
//! transaction as the operation: a refused request leaves its key free.

use std::sync::Arc;

use gridflow_store::{IdempotencyRecord, OperationDetail, Store, StoreTx};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::asset::Disposal;
use crate::ops::{Posted, Warning};

/// The key a client sent with a request, and what identifies that request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey {
    pub key: Uuid,
    /// The SHA-256 of the request's method, path and raw body.
    pub request_hash: [u8; 32],
}

impl IdempotencyKey {
    /// `key` for the request `method path` with `body`.
    pub fn new(key: Uuid, method: &str, path: &str, body: &[u8]) -> Self {
        // Neither a method nor a path can hold a space or a line break, so the three parts
        // cannot run into each other.
        let request_hash = Sha256::new()
            .chain_update(method)
            .chain_update(" ")
            .chain_update(path)
            .chain_update("\n")
            .chain_update(body)
            .finalize()
            .into();
        IdempotencyKey { key, request_hash }
    }
}

/// Who records an operation, and the key of the request if it has one.
#[derive(Debug, Clone)]
pub struct Actor {
    /// The signed-in user, recorded as `created_by`.
    pub user_id: Uuid,
    pub key: Option<IdempotencyKey>,
}

/// What a recorded request was answered with besides the operation: the JSON of
/// [`IdempotencyRecord::warnings_json`].
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Answer {
    pub warnings: Vec<Warning>,
    /// Only a disposal has them. Nothing else tells them from the depreciation that a period
    /// close or an earlier, cancelled disposal posted for the asset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depreciation_ids: Vec<Uuid>,
}

/// Begins the transaction of an operation and claims the actor's key, if there is one, as its
/// first lock.
///
/// A key that already recorded this same request of this same user is the internal
/// [`ApiError::AlreadyRecorded`]; with any other request or user it is
/// `409 idempotency_key_reused`, which says nothing about the operation.
pub(super) async fn begin(
    store: &Arc<dyn Store>,
    actor: &Actor,
) -> Result<Box<dyn StoreTx>, ApiError> {
    let mut tx = store.begin().await?;
    if let Some(key) = &actor.key
        && let Some(record) = tx.claim_idempotency_key(key.key).await?
    {
        return Err(
            if record.user_id == actor.user_id && record.request_hash == key.request_hash {
                ApiError::AlreadyRecorded(Box::new(record))
            } else {
                ApiError::Conflict("idempotency_key_reused")
            },
        );
    }
    Ok(tx)
}

/// Stores the record of the actor's key, if there is one, for operation `operation_id`.
pub(super) async fn store_answer(
    tx: &mut dyn StoreTx,
    actor: &Actor,
    operation_id: Uuid,
    answer: &Answer,
) -> Result<(), ApiError> {
    let Some(key) = &actor.key else {
        return Ok(());
    };
    let warnings_json = serde_json::to_string(answer)
        .map_err(|error| ApiError::Backend(format!("idempotency record: {error}")))?;
    tx.insert_idempotency_record(&IdempotencyRecord {
        key: key.key,
        user_id: actor.user_id,
        request_hash: key.request_hash,
        operation_id,
        warnings_json,
    })
    .await?;
    Ok(())
}

/// Answers a retry: [`ApiError::AlreadyRecorded`] becomes the operation as it stands now, which
/// may have been cancelled since, with the warnings it was first answered with, and `true`. Any
/// other result is kept, with `false`.
pub async fn replay(
    store: &Arc<dyn Store>,
    result: Result<Posted, ApiError>,
) -> Result<(Posted, bool), ApiError> {
    match result {
        Err(ApiError::AlreadyRecorded(record)) => {
            let (detail, answer) = read_back(store, &record).await?;
            Ok(((detail, answer.warnings), true))
        }
        other => Ok((other?, false)),
    }
}

/// [`replay`] for a disposal, which also answers with the depreciation it posted first.
pub async fn replay_disposal(
    store: &Arc<dyn Store>,
    result: Result<Disposal, ApiError>,
) -> Result<(Disposal, bool), ApiError> {
    match result {
        Err(ApiError::AlreadyRecorded(record)) => {
            let (detail, answer) = read_back(store, &record).await?;
            let disposal = Disposal {
                detail,
                depreciation_ids: answer.depreciation_ids,
                warnings: answer.warnings,
            };
            Ok((disposal, true))
        }
        other => Ok((other?, false)),
    }
}

async fn read_back(
    store: &Arc<dyn Store>,
    record: &IdempotencyRecord,
) -> Result<(OperationDetail, Answer), ApiError> {
    let answer = serde_json::from_str(&record.warnings_json)
        .map_err(|error| ApiError::Backend(format!("idempotency record: {error}")))?;
    Ok((store.operation_detail(record.operation_id).await?, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_covers_the_method_the_path_and_the_body() {
        let hash = |method, path, body: &str| {
            IdempotencyKey::new(Uuid::nil(), method, path, body.as_bytes()).request_hash
        };
        let sale = hash("POST", "/api/v1/sales", "{}");
        assert_eq!(sale, hash("POST", "/api/v1/sales", "{}"));
        for other in [
            hash("PUT", "/api/v1/sales", "{}"),
            hash("POST", "/api/v1/purchases", "{}"),
            hash("POST", "/api/v1/sales", "{ }"),
        ] {
            assert_ne!(sale, other);
        }
    }
}
