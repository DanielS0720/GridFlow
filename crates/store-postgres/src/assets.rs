//! Fixed assets.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to. Fixed assets come last in the lock order,
//! and their lock methods take the rows `FOR UPDATE` in ascending id order.

use chrono::NaiveDate;
use gridflow_core::AssetCategory;
use gridflow_store::{AssetStatus, FixedAsset, StoreError};
use sqlx::error::ErrorKind;
use sqlx::{Executor, PgConnection, Postgres};
use uuid::Uuid;

use crate::{backend, corrupt, is_violation};

const ASSET_RANGE: &str = "a fixed asset needs a positive cost, an annual rate from 1 to 10000 \
                           basis points and accumulated depreciation from 0 to its cost";

fn asset_range() -> StoreError {
    StoreError::Invalid(ASSET_RANGE.to_owned())
}

/// A write that breaks one of the table's range checks fails with `Invalid`.
fn asset_write_error(error: sqlx::Error) -> StoreError {
    if is_violation(&error, ErrorKind::CheckViolation) {
        asset_range()
    } else {
        backend(error)
    }
}

pub(crate) struct AssetRow {
    pub(crate) id: Uuid,
    pub(crate) operation_id: Uuid,
    pub(crate) name: String,
    pub(crate) category: String,
    pub(crate) cost_base: i64,
    pub(crate) annual_rate_bp: i32,
    pub(crate) in_service_date: NaiveDate,
    pub(crate) depreciated_through: Option<NaiveDate>,
    pub(crate) accumulated_base: i64,
    pub(crate) status: String,
    pub(crate) disposal_operation_id: Option<Uuid>,
}

impl AssetRow {
    pub(crate) fn into_asset(self) -> Result<FixedAsset, StoreError> {
        Ok(FixedAsset {
            id: self.id,
            operation_id: self.operation_id,
            name: self.name,
            category: AssetCategory::from_key(&self.category)
                .ok_or_else(|| corrupt("asset category", &self.category, "unknown category"))?,
            cost_base: self.cost_base,
            annual_rate_bp: u32::try_from(self.annual_rate_bp)
                .map_err(|error| corrupt("annual rate", &self.annual_rate_bp.to_string(), error))?,
            in_service_date: self.in_service_date,
            depreciated_through: self.depreciated_through,
            accumulated_base: self.accumulated_base,
            status: AssetStatus::from_key(&self.status)
                .ok_or_else(|| corrupt("asset status", &self.status, "unknown status"))?,
            disposal_operation_id: self.disposal_operation_id,
        })
    }
}

pub(crate) async fn insert_fixed_asset(
    conn: &mut PgConnection,
    asset: &FixedAsset,
) -> Result<(), StoreError> {
    // A rate that does not fit the INTEGER column is out of range like one the CHECK refuses.
    let annual_rate_bp = i32::try_from(asset.annual_rate_bp).map_err(|_| asset_range())?;
    sqlx::query!(
        "INSERT INTO fixed_assets
             (id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
              depreciated_through, accumulated_base, status, disposal_operation_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        asset.id,
        asset.operation_id,
        asset.name,
        asset.category.key(),
        asset.cost_base,
        annual_rate_bp,
        asset.in_service_date,
        asset.depreciated_through,
        asset.accumulated_base,
        asset.status.key(),
        asset.disposal_operation_id
    )
    .execute(conn)
    .await
    .map_err(asset_write_error)?;
    Ok(())
}

pub(crate) async fn fetch_fixed_asset<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    id: Uuid,
) -> Result<FixedAsset, StoreError> {
    sqlx::query_as!(
        AssetRow,
        "SELECT id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
                depreciated_through, accumulated_base, status, disposal_operation_id
         FROM fixed_assets WHERE id = $1",
        id
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_asset()
}

pub(crate) async fn lock_fixed_assets(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Vec<FixedAsset>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let rows = sqlx::query_as!(
        AssetRow,
        "SELECT id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
                depreciated_through, accumulated_base, status, disposal_operation_id
         FROM fixed_assets WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        &ids[..]
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?;
    if rows.len() != ids.len() {
        return Err(StoreError::NotFound);
    }
    rows.into_iter().map(AssetRow::into_asset).collect()
}

pub(crate) async fn lock_active_fixed_assets(
    conn: &mut PgConnection,
) -> Result<Vec<FixedAsset>, StoreError> {
    sqlx::query_as!(
        AssetRow,
        "SELECT id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
                depreciated_through, accumulated_base, status, disposal_operation_id
         FROM fixed_assets WHERE status = 'active' ORDER BY id FOR UPDATE",
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?
    .into_iter()
    .map(AssetRow::into_asset)
    .collect()
}

pub(crate) async fn list_fixed_assets<'e>(
    executor: impl Executor<'e, Database = Postgres>,
) -> Result<Vec<FixedAsset>, StoreError> {
    sqlx::query_as!(
        AssetRow,
        "SELECT id, operation_id, name, category, cost_base, annual_rate_bp, in_service_date,
                depreciated_through, accumulated_base, status, disposal_operation_id
         FROM fixed_assets ORDER BY id",
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(AssetRow::into_asset)
    .collect()
}

pub(crate) async fn update_fixed_asset(
    conn: &mut PgConnection,
    id: Uuid,
    depreciated_through: Option<NaiveDate>,
    accumulated_base: i64,
    status: AssetStatus,
    disposal_operation_id: Option<Uuid>,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE fixed_assets
         SET depreciated_through = $2, accumulated_base = $3, status = $4,
             disposal_operation_id = $5
         WHERE id = $1",
        id,
        depreciated_through,
        accumulated_base,
        status.key(),
        disposal_operation_id
    )
    .execute(conn)
    .await
    .map_err(asset_write_error)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}
