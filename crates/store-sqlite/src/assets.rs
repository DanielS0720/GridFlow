//! Fixed assets.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to. The transaction holds the database write
//! lock from `BEGIN IMMEDIATE`, so the lock methods are plain reads.

use gridflow_core::AssetCategory;
use gridflow_store::{AssetStatus, FixedAsset, StoreError};
use sqlx::error::ErrorKind;
use sqlx::{Executor, Sqlite, SqliteConnection};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::{backend, corrupt, decode_date, encode_date, is_violation};

const ASSET_RANGE: &str = "a fixed asset needs a positive cost, an annual rate from 1 to 10000 \
                           basis points and accumulated depreciation from 0 to its cost";

/// A write that breaks one of the table's range checks fails with `Invalid`.
fn asset_write_error(error: sqlx::Error) -> StoreError {
    if is_violation(&error, ErrorKind::CheckViolation) {
        StoreError::Invalid(ASSET_RANGE.to_owned())
    } else {
        backend(error)
    }
}

pub(crate) struct AssetRow {
    pub(crate) id: Hyphenated,
    pub(crate) operation_id: Hyphenated,
    pub(crate) name: String,
    pub(crate) category: String,
    pub(crate) cost_base: i64,
    pub(crate) annual_rate_bp: i64,
    pub(crate) in_service_date: String,
    pub(crate) depreciated_through: Option<String>,
    pub(crate) accumulated_base: i64,
    pub(crate) status: String,
    pub(crate) disposal_operation_id: Option<Hyphenated>,
}

impl AssetRow {
    pub(crate) fn into_asset(self) -> Result<FixedAsset, StoreError> {
        Ok(FixedAsset {
            id: self.id.into_uuid(),
            operation_id: self.operation_id.into_uuid(),
            name: self.name,
            category: AssetCategory::from_key(&self.category)
                .ok_or_else(|| corrupt("asset category", &self.category, "unknown category"))?,
            cost_base: self.cost_base,
            annual_rate_bp: u32::try_from(self.annual_rate_bp)
                .map_err(|error| corrupt("annual rate", &self.annual_rate_bp.to_string(), error))?,
            in_service_date: decode_date(&self.in_service_date)?,
            depreciated_through: self
                .depreciated_through
                .as_deref()
                .map(decode_date)
                .transpose()?,
            accumulated_base: self.accumulated_base,
            status: AssetStatus::from_key(&self.status)
                .ok_or_else(|| corrupt("asset status", &self.status, "unknown status"))?,
            disposal_operation_id: self.disposal_operation_id.map(Hyphenated::into_uuid),
        })
    }
}

pub(crate) async fn insert_fixed_asset(
    conn: &mut SqliteConnection,
    asset: &FixedAsset,
) -> Result<(), StoreError> {
    let in_service_date = encode_date(asset.in_service_date)?;
    let depreciated_through = asset.depreciated_through.map(encode_date).transpose()?;
    let annual_rate_bp = i64::from(asset.annual_rate_bp);
    sqlx::query!(
        "INSERT INTO fixed_assets
             (id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
              depreciated_through, accumulated_base, status, disposal_operation_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        asset.id.hyphenated(),
        asset.operation_id.hyphenated(),
        asset.name,
        asset.category.key(),
        asset.cost_base,
        annual_rate_bp,
        in_service_date,
        depreciated_through,
        asset.accumulated_base,
        asset.status.key(),
        asset.disposal_operation_id.map(|id| id.hyphenated())
    )
    .execute(&mut *conn)
    .await
    .map_err(asset_write_error)?;
    Ok(())
}

pub(crate) async fn fetch_fixed_asset<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<FixedAsset, StoreError> {
    sqlx::query_as!(
        AssetRow,
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  name AS "name!", category AS "category!", cost_base AS "cost_base!: i64",
                  annual_rate_bp AS "annual_rate_bp!: i64",
                  in_service_date AS "in_service_date!",
                  depreciated_through AS "depreciated_through?",
                  accumulated_base AS "accumulated_base!: i64", status AS "status!",
                  disposal_operation_id AS "disposal_operation_id?: Hyphenated"
           FROM fixed_assets WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_asset()
}

pub(crate) async fn lock_fixed_assets(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<FixedAsset>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut assets = Vec::with_capacity(ids.len());
    for id in ids {
        assets.push(fetch_fixed_asset(&mut *conn, id).await?);
    }
    Ok(assets)
}

pub(crate) async fn active_fixed_assets<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
) -> Result<Vec<FixedAsset>, StoreError> {
    sqlx::query_as!(
        AssetRow,
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  name AS "name!", category AS "category!", cost_base AS "cost_base!: i64",
                  annual_rate_bp AS "annual_rate_bp!: i64",
                  in_service_date AS "in_service_date!",
                  depreciated_through AS "depreciated_through?",
                  accumulated_base AS "accumulated_base!: i64", status AS "status!",
                  disposal_operation_id AS "disposal_operation_id?: Hyphenated"
           FROM fixed_assets WHERE status = 'active' ORDER BY id"#
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(AssetRow::into_asset)
    .collect()
}

pub(crate) async fn list_fixed_assets<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
) -> Result<Vec<FixedAsset>, StoreError> {
    sqlx::query_as!(
        AssetRow,
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  name AS "name!", category AS "category!", cost_base AS "cost_base!: i64",
                  annual_rate_bp AS "annual_rate_bp!: i64",
                  in_service_date AS "in_service_date!",
                  depreciated_through AS "depreciated_through?",
                  accumulated_base AS "accumulated_base!: i64", status AS "status!",
                  disposal_operation_id AS "disposal_operation_id?: Hyphenated"
           FROM fixed_assets ORDER BY id"#
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(AssetRow::into_asset)
    .collect()
}

pub(crate) async fn update_fixed_asset(
    conn: &mut SqliteConnection,
    id: Uuid,
    depreciated_through: Option<chrono::NaiveDate>,
    accumulated_base: i64,
    status: AssetStatus,
    disposal_operation_id: Option<Uuid>,
) -> Result<(), StoreError> {
    let depreciated_through = depreciated_through.map(encode_date).transpose()?;
    let result = sqlx::query!(
        "UPDATE fixed_assets
         SET depreciated_through = ?, accumulated_base = ?, status = ?, disposal_operation_id = ?
         WHERE id = ?",
        depreciated_through,
        accumulated_base,
        status.key(),
        disposal_operation_id.map(|id| id.hyphenated()),
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(asset_write_error)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}
