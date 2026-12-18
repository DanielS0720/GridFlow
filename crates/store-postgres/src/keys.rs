//! The startup backfill of product comparison keys (see [`gridflow_store::product_key`]).

use gridflow_store::{ProductKeyRow, StoreError, plan_product_key_backfill};
use sqlx::PgPool;

use crate::backend;

/// Gives every product that has no comparison keys yet its keys, renaming a product whose name
/// or SKU now collides with an older one (see [`plan_product_key_backfill`]).
///
/// It runs after the migrations on every start. It is a read-only check unless some product has
/// no keys. The writes happen in one transaction that first locks the `products` table against
/// other writers (`SHARE ROW EXCLUSIVE` conflicts with itself), then reads the products. Servers
/// that start at the same moment therefore take turns: the first backfills, and each later one
/// reads the keys the first committed (READ COMMITTED) and finds nothing left to do. A failure
/// leaves every product exactly as it was.
pub(crate) async fn backfill_product_keys(pool: &PgPool) -> Result<(), StoreError> {
    let pending = sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM products
               WHERE name_key IS NULL OR (sku IS NOT NULL AND sku_key IS NULL)
           ) AS "pending!""#
    )
    .fetch_one(pool)
    .await
    .map_err(backend)?;
    if !pending {
        return Ok(());
    }

    let mut tx = pool
        .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
        .await
        .map_err(backend)?;
    sqlx::query("LOCK TABLE products IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
    let rows: Vec<ProductKeyRow> =
        sqlx::query!("SELECT id, sku, name, sku_key, name_key FROM products ORDER BY id")
            .fetch_all(&mut *tx)
            .await
            .map_err(backend)?
            .into_iter()
            .map(|row| ProductKeyRow {
                id: row.id,
                sku: row.sku,
                name: row.name,
                sku_key: row.sku_key,
                name_key: row.name_key,
            })
            .collect();
    for fix in plan_product_key_backfill(&rows) {
        if fix.name_renamed || fix.sku_renamed {
            tracing::warn!(
                product_id = %fix.id,
                name = %fix.name,
                sku = ?fix.sku,
                name_renamed = fix.name_renamed,
                sku_renamed = fix.sku_renamed,
                "renamed a product whose name or SKU matched an older product apart from upper/lower case"
            );
        }
        sqlx::query!(
            "UPDATE products SET name = $2, sku = $3, name_key = $4, sku_key = $5 WHERE id = $1",
            fix.id,
            fix.name,
            fix.sku,
            fix.name_key,
            fix.sku_key
        )
        .execute(&mut *tx)
        .await
        .map_err(backend)?;
    }
    tx.commit().await.map_err(backend)
}
