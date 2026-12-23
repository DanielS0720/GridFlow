//! FIFO layers, consumptions, serial items and serial movements, and the stock read from them.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to.
//!
//! Layers are never locked: the caller holds the product's row lock
//! ([`StoreTx::lock_products`](gridflow_store::StoreTx::lock_products)), and every transaction
//! that reads a product's layers for a check, or changes them, takes that lock first, so they
//! queue on it. Under READ COMMITTED a layer read before the lock can be stale by the time the
//! lock is granted, so callers lock the products before reading the layers and serial items
//! their checks use. Serial items follow the same rule: the product lock comes first, and that is
//! what serializes them. Reading serial items also locks them `FOR UPDATE`, after their product,
//! as defence in depth.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use gridflow_core::Quantity;
use gridflow_store::{
    Consumption, CostAdjustment, CostCorrection, CostTarget, Direction, InventoryLayer,
    LaterConsumption, SerialItem, SerialMovement, SerialStatus, StockLeft, StockRow, StoreError,
};
use sqlx::error::ErrorKind;
use sqlx::{Executor, PgConnection, PgPool, Postgres};
use uuid::Uuid;

use crate::{backend, corrupt, is_violation};

/// One serial unit is this many thousandths.
const UNIT_MILLI: i64 = 1_000;

const LAYER_RANGE: &str = "a layer needs a positive quantity in, a quantity remaining from 0 to it, \
                           and costs that are not negative";
const CONSUMPTION_RANGE: &str =
    "a consumption needs a positive quantity and a cost that is not negative";
const SERIAL_COST: &str = "a serial item's cost cannot be negative";
const ADJUSTMENT_AMOUNT: &str = "a cost adjustment needs an amount other than zero";

/// A write to a table with range checks fails with `Invalid(message)` when one is broken.
fn range_write_error(message: &'static str) -> impl Fn(sqlx::Error) -> StoreError {
    move |error| {
        if is_violation(&error, ErrorKind::CheckViolation) {
            StoreError::Invalid(message.to_owned())
        } else {
            backend(error)
        }
    }
}

struct LayerRow {
    id: Uuid,
    product_id: Uuid,
    operation_id: Uuid,
    line_no: i32,
    layer_date: NaiveDate,
    qty_in: i64,
    cost_in: i64,
    qty_remaining: i64,
    cost_remaining: i64,
    active: bool,
}

impl LayerRow {
    fn into_layer(self) -> InventoryLayer {
        InventoryLayer {
            id: self.id,
            product_id: self.product_id,
            operation_id: self.operation_id,
            line_no: self.line_no,
            date: self.layer_date,
            qty_in: Quantity::from_milli(self.qty_in),
            cost_in: self.cost_in,
            qty_remaining: Quantity::from_milli(self.qty_remaining),
            cost_remaining: self.cost_remaining,
            active: self.active,
        }
    }
}

struct SerialItemRow {
    id: Uuid,
    product_id: Uuid,
    serial: String,
    cost: i64,
    status: String,
}

impl SerialItemRow {
    fn into_item(self) -> Result<SerialItem, StoreError> {
        Ok(SerialItem {
            id: self.id,
            product_id: self.product_id,
            serial: self.serial,
            cost: self.cost,
            status: SerialStatus::from_key(&self.status)
                .ok_or_else(|| corrupt("serial status", &self.status, "unknown status"))?,
        })
    }
}

pub(crate) async fn open_layers<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    product_id: Uuid,
    through: NaiveDate,
) -> Result<Vec<InventoryLayer>, StoreError> {
    Ok(sqlx::query_as!(
        LayerRow,
        "SELECT id, product_id, operation_id, line_no, layer_date, qty_in, cost_in, qty_remaining,
                cost_remaining, active
         FROM inventory_layers
         WHERE product_id = $1 AND active AND qty_remaining > 0 AND layer_date <= $2
         ORDER BY layer_date, id",
        product_id,
        through
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LayerRow::into_layer)
    .collect())
}

pub(crate) async fn layers_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<InventoryLayer>, StoreError> {
    Ok(sqlx::query_as!(
        LayerRow,
        "SELECT id, product_id, operation_id, line_no, layer_date, qty_in, cost_in, qty_remaining,
                cost_remaining, active
         FROM inventory_layers WHERE operation_id = $1 ORDER BY line_no, id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LayerRow::into_layer)
    .collect())
}

pub(crate) async fn layers_by_id(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Vec<InventoryLayer>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let layers: Vec<InventoryLayer> = sqlx::query_as!(
        LayerRow,
        "SELECT id, product_id, operation_id, line_no, layer_date, qty_in, cost_in, qty_remaining,
                cost_remaining, active
         FROM inventory_layers WHERE id = ANY($1) ORDER BY id",
        &ids[..]
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LayerRow::into_layer)
    .collect();
    if layers.len() != ids.len() {
        return Err(StoreError::NotFound);
    }
    Ok(layers)
}

pub(crate) async fn insert_layer(
    conn: &mut PgConnection,
    layer: &InventoryLayer,
) -> Result<(), StoreError> {
    sqlx::query!(
        "INSERT INTO inventory_layers
             (id, product_id, operation_id, line_no, layer_date, qty_in, cost_in, qty_remaining,
              cost_remaining, active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        layer.id,
        layer.product_id,
        layer.operation_id,
        layer.line_no,
        layer.date,
        layer.qty_in.milli(),
        layer.cost_in,
        layer.qty_remaining.milli(),
        layer.cost_remaining,
        layer.active
    )
    .execute(conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    Ok(())
}

pub(crate) async fn update_layer(
    conn: &mut PgConnection,
    id: Uuid,
    qty_remaining: Quantity,
    cost_remaining: i64,
    active: bool,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE inventory_layers SET qty_remaining = $2, cost_remaining = $3, active = $4
         WHERE id = $1",
        id,
        qty_remaining.milli(),
        cost_remaining,
        active
    )
    .execute(conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn reprice_layer(
    conn: &mut PgConnection,
    id: Uuid,
    cost_in: i64,
    cost_remaining: i64,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE inventory_layers SET cost_in = $2, cost_remaining = $3 WHERE id = $1",
        id,
        cost_in,
        cost_remaining
    )
    .execute(conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_consumptions(
    conn: &mut PgConnection,
    rows: &[Consumption],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO inventory_consumptions (operation_id, line_no, layer_id, quantity, cost)
             VALUES ($1, $2, $3, $4, $5)",
            row.operation_id,
            row.line_no,
            row.layer_id,
            row.quantity.milli(),
            row.cost
        )
        .execute(&mut *conn)
        .await
        .map_err(range_write_error(CONSUMPTION_RANGE))?;
    }
    Ok(())
}

pub(crate) async fn consumptions_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<Consumption>, StoreError> {
    Ok(sqlx::query!(
        "SELECT operation_id, line_no, layer_id, quantity, cost
         FROM inventory_consumptions WHERE operation_id = $1 ORDER BY line_no, layer_id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| Consumption {
        operation_id: row.operation_id,
        line_no: row.line_no,
        layer_id: row.layer_id,
        quantity: Quantity::from_milli(row.quantity),
        cost: row.cost,
    })
    .collect())
}

pub(crate) async fn later_consumptions<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    product_id: Uuid,
    date: NaiveDate,
) -> Result<Vec<LaterConsumption>, StoreError> {
    Ok(sqlx::query!(
        r#"SELECT c.layer_id, o.op_date AS used_on, back.op_date AS "back_on?", c.quantity, c.cost
         FROM inventory_layers l
         JOIN inventory_consumptions c ON c.layer_id = l.id
         JOIN operations o ON o.id = c.operation_id
         LEFT JOIN operations back ON back.cancels_id = o.id
         WHERE l.product_id = $1 AND l.active AND l.qty_remaining > 0
               AND ((o.status = 'active' AND o.op_date > $2)
                    OR (back.op_date > $2 AND back.op_date > o.op_date))
         ORDER BY c.layer_id, o.op_date, c.operation_id, c.line_no"#,
        product_id,
        date
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| LaterConsumption {
        layer_id: row.layer_id,
        used_on: row.used_on,
        back_on: row.back_on,
        quantity: Quantity::from_milli(row.quantity),
        cost: row.cost,
    })
    .collect())
}

pub(crate) async fn layer_last_moved<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    layer_id: Uuid,
) -> Result<Option<NaiveDate>, StoreError> {
    sqlx::query_scalar!(
        "SELECT MAX(CASE o.status WHEN 'active' THEN o.op_date ELSE back.op_date END)
         FROM inventory_consumptions c JOIN operations o ON o.id = c.operation_id
         LEFT JOIN operations back ON back.cancels_id = o.id
         WHERE c.layer_id = $1 AND (o.status = 'active' OR back.op_date > o.op_date)",
        layer_id
    )
    .fetch_one(executor)
    .await
    .map_err(backend)
}

/// The target of a cost adjustment row, which has exactly one of a layer and a serial item.
fn decode_target(
    operation_id: Uuid,
    layer_id: Option<Uuid>,
    serial_item_id: Option<Uuid>,
) -> Result<CostTarget, StoreError> {
    match (layer_id, serial_item_id) {
        (Some(id), None) => Ok(CostTarget::Layer(id)),
        (None, Some(id)) => Ok(CostTarget::SerialItem(id)),
        _ => Err(corrupt(
            "cost adjustment",
            &operation_id.to_string(),
            "needs exactly one of a layer and a serial item",
        )),
    }
}

pub(crate) async fn cost_corrections<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    product_id: Uuid,
) -> Result<Vec<CostCorrection>, StoreError> {
    sqlx::query!(
        r#"SELECT o.id AS operation_id, a.layer_id AS "layer_id?",
                a.serial_item_id AS "serial_item_id?", o.op_date AS corrected_on,
                back.op_date AS "back_on?"
         FROM (SELECT adjusted.* FROM inventory_layers l
               JOIN cost_adjustments adjusted ON adjusted.layer_id = l.id
               WHERE l.product_id = $1 AND l.active AND l.qty_remaining > 0
               UNION ALL
               SELECT adjusted.* FROM serial_items i
               JOIN cost_adjustments adjusted ON adjusted.serial_item_id = i.id
               WHERE i.product_id = $1 AND i.status = 'in_stock') a
         JOIN operations o ON o.id = a.operation_id
         LEFT JOIN operations back ON back.cancels_id = o.id
         WHERE o.kind = 'cost_correction'
               AND (o.status = 'active' OR back.op_date > o.op_date)
         ORDER BY o.id, a.layer_id, a.serial_item_id"#,
        product_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(CostCorrection {
            operation_id: row.operation_id,
            target: decode_target(row.operation_id, row.layer_id, row.serial_item_id)?,
            corrected_on: row.corrected_on,
            back_on: row.back_on,
        })
    })
    .collect()
}

/// The items of a product whose serial is in `serials`, in that order, once each: for each serial
/// the live item (`in_stock` or `sold`) if there is one, else the newest item by id that is not
/// cancelled. Every item of those serials that is not cancelled is taken `FOR UPDATE` in
/// ascending id order, the ones that are not chosen included.
pub(crate) async fn serial_items(
    conn: &mut PgConnection,
    product_id: Uuid,
    serials: &[String],
) -> Result<Vec<SerialItem>, StoreError> {
    if serials.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as!(
        SerialItemRow,
        "SELECT id, product_id, serial, cost, status
         FROM serial_items
         WHERE product_id = $1 AND serial = ANY($2) AND status <> 'cancelled'
         ORDER BY id FOR UPDATE",
        product_id,
        serials
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?;
    // The rows come in ascending id order, so a later item of the same serial is the newer one,
    // and it replaces the one held so far unless that one is live. There is at most one live
    // item per serial.
    let mut found: HashMap<String, SerialItem> = HashMap::with_capacity(rows.len());
    for row in rows {
        let item = row.into_item()?;
        if found
            .get(&item.serial)
            .is_some_and(|held| held.status.is_live())
        {
            continue;
        }
        found.insert(item.serial.clone(), item);
    }
    // Taking each item out of the map as it is found drops repeated serials.
    Ok(serials
        .iter()
        .filter_map(|serial| found.remove(serial))
        .collect())
}

pub(crate) async fn lock_serial_items(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Vec<SerialItem>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let rows = sqlx::query_as!(
        SerialItemRow,
        "SELECT id, product_id, serial, cost, status
         FROM serial_items WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        &ids[..]
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?;
    if rows.len() != ids.len() {
        return Err(StoreError::NotFound);
    }
    rows.into_iter().map(SerialItemRow::into_item).collect()
}

pub(crate) async fn insert_serial_item(
    conn: &mut PgConnection,
    item: &SerialItem,
) -> Result<(), StoreError> {
    // `ON CONFLICT DO NOTHING` names only the (product, serial) rule of the live items (in stock
    // or sold), so an id that already exists is still an error, and a taken serial is told apart
    // without aborting the transaction.
    let result = sqlx::query!(
        "INSERT INTO serial_items (id, product_id, serial, cost, status)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (product_id, serial) WHERE status IN ('in_stock', 'sold') DO NOTHING",
        item.id,
        item.product_id,
        item.serial,
        item.cost,
        item.status.key()
    )
    .execute(conn)
    .await
    .map_err(range_write_error(SERIAL_COST))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::Conflict("serial_taken"));
    }
    Ok(())
}

/// The error of changing a serial item's status or cost. The only unique rule an update can
/// break is the (product, serial) rule of the live items: making an item live while another live
/// item has its serial is `Conflict("serial_taken")`. On PostgreSQL the failed statement aborts
/// the transaction, so the caller rolls it back.
fn serial_status_error(error: sqlx::Error) -> StoreError {
    if is_violation(&error, ErrorKind::UniqueViolation) {
        StoreError::Conflict("serial_taken")
    } else {
        range_write_error(SERIAL_COST)(error)
    }
}

pub(crate) async fn set_serial_status(
    conn: &mut PgConnection,
    id: Uuid,
    status: SerialStatus,
    cost: Option<i64>,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE serial_items SET status = $2, cost = COALESCE($3, cost) WHERE id = $1",
        id,
        status.key(),
        cost
    )
    .execute(conn)
    .await
    .map_err(serial_status_error)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_serial_movements(
    conn: &mut PgConnection,
    rows: &[SerialMovement],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO serial_movements (serial_item_id, operation_id, line_no, direction, cost)
             VALUES ($1, $2, $3, $4, $5)",
            row.serial_item_id,
            row.operation_id,
            row.line_no,
            row.direction.key(),
            row.cost
        )
        .execute(&mut *conn)
        .await
        .map_err(backend)?;
    }
    Ok(())
}

pub(crate) async fn serial_movements_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<SerialMovement>, StoreError> {
    sqlx::query!(
        "SELECT serial_item_id, operation_id, line_no, direction, cost
         FROM serial_movements WHERE operation_id = $1 ORDER BY line_no, serial_item_id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(SerialMovement {
            serial_item_id: row.serial_item_id,
            operation_id: row.operation_id,
            line_no: row.line_no,
            direction: Direction::from_key(&row.direction)
                .ok_or_else(|| corrupt("direction", &row.direction, "unknown direction"))?,
            cost: row.cost,
        })
    })
    .collect()
}

pub(crate) async fn serial_stock_dates(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = sqlx::query!(
        r#"SELECT m.serial_item_id,
                  MAX(CASE m.direction WHEN 'in' THEN o.op_date ELSE back.op_date END)
                      AS "op_date!"
           FROM serial_movements m JOIN operations o ON o.id = m.operation_id
           LEFT JOIN operations back ON back.cancels_id = o.id
           WHERE m.serial_item_id = ANY($1)
                 AND ((m.direction = 'in' AND o.status = 'active')
                      OR (m.direction = 'out' AND back.op_date > o.op_date))
           GROUP BY m.serial_item_id"#,
        ids
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| (row.serial_item_id, row.op_date))
        .collect())
}

pub(crate) async fn insert_cost_adjustments(
    conn: &mut PgConnection,
    rows: &[CostAdjustment],
) -> Result<(), StoreError> {
    for row in rows {
        let (layer_id, serial_item_id) = match row.target {
            CostTarget::Layer(id) => (Some(id), None),
            CostTarget::SerialItem(id) => (None, Some(id)),
        };
        sqlx::query!(
            "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
             VALUES ($1, $2, $3, $4)",
            row.operation_id,
            layer_id,
            serial_item_id,
            row.amount
        )
        .execute(&mut *conn)
        .await
        .map_err(range_write_error(ADJUSTMENT_AMOUNT))?;
    }
    Ok(())
}

pub(crate) async fn cost_adjustments_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<CostAdjustment>, StoreError> {
    sqlx::query!(
        "SELECT operation_id, layer_id, serial_item_id, amount
         FROM cost_adjustments WHERE operation_id = $1
         ORDER BY layer_id IS NULL, layer_id, serial_item_id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(CostAdjustment {
            operation_id: row.operation_id,
            target: decode_target(row.operation_id, row.layer_id, row.serial_item_id)?,
            amount: row.amount,
        })
    })
    .collect()
}

pub(crate) async fn serial_items_for_product<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    product_id: Uuid,
    status: Option<SerialStatus>,
) -> Result<Vec<SerialItem>, StoreError> {
    // The "C" collation compares bytes, like SQLite does, whatever the database's locale is.
    sqlx::query_as!(
        SerialItemRow,
        r#"SELECT id, product_id, serial, cost, status
           FROM serial_items
           WHERE product_id = $1 AND ($2::TEXT IS NULL OR status = $2)
           ORDER BY serial COLLATE "C", id"#,
        product_id,
        status.map(|status| status.key())
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(SerialItemRow::into_item)
    .collect()
}

/// One statement, so the layers and the units are from one moment.
pub(crate) async fn opening_stock_left<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<StockLeft>, StoreError> {
    Ok(sqlx::query!(
        r#"SELECT line_no AS "line_no!", serial AS "serial?", quantity AS "quantity!",
                  loaded AS "loaded!", cost AS "cost!"
           FROM (SELECT l.line_no, NULL::TEXT AS serial, l.qty_remaining AS quantity,
                        o.subtotal_base AS loaded, l.cost_remaining AS cost
                 FROM inventory_layers l
                 JOIN operation_lines o
                      ON o.operation_id = l.operation_id AND o.line_no = l.line_no
                 WHERE l.operation_id = $1 AND l.active AND l.qty_remaining > 0
                 UNION ALL
                 SELECT m.line_no, i.serial, $2::BIGINT, m.cost, i.cost
                 FROM serial_movements m JOIN serial_items i ON i.id = m.serial_item_id
                 WHERE m.operation_id = $1 AND m.direction = 'in' AND i.status = 'in_stock') g
           ORDER BY line_no, serial COLLATE "C""#,
        operation_id,
        UNIT_MILLI
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| StockLeft {
        line_no: row.line_no,
        serial: row.serial,
        quantity: Quantity::from_milli(row.quantity),
        loaded_base: row.loaded,
        cost_base: row.cost,
    })
    .collect())
}

pub(crate) async fn product_exists<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    id: Uuid,
) -> Result<bool, StoreError> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM products WHERE id = $1) AS "exists!""#,
        id
    )
    .fetch_one(executor)
    .await
    .map_err(backend)
}

pub(crate) async fn stock(pool: &PgPool) -> Result<Vec<StockRow>, StoreError> {
    // `SUM` of a BIGINT is a NUMERIC, so the totals are exact beyond 2^53. They are cast back to
    // BIGINT, which fails loudly instead of wrapping if one does not fit.
    let from_layers = sqlx::query!(
        r#"SELECT l.product_id AS "product_id!",
                  COALESCE(SUM(l.qty_remaining) FILTER (WHERE l.active), 0)::BIGINT
                      AS "on_hand!",
                  COALESCE(SUM(l.cost_remaining) FILTER (WHERE l.active), 0)::BIGINT
                      AS "value_base!"
           FROM inventory_layers l JOIN products p ON p.id = l.product_id
           WHERE NOT p.serial_tracked
           GROUP BY l.product_id"#
    )
    .fetch_all(pool)
    .await
    .map_err(backend)?;
    let from_serials = sqlx::query!(
        r#"SELECT s.product_id AS "product_id!",
                  COUNT(*) FILTER (WHERE s.status = 'in_stock') AS "units!",
                  COALESCE(SUM(s.cost) FILTER (WHERE s.status = 'in_stock'), 0)::BIGINT
                      AS "value_base!"
           FROM serial_items s JOIN products p ON p.id = s.product_id
           WHERE p.serial_tracked
           GROUP BY s.product_id"#
    )
    .fetch_all(pool)
    .await
    .map_err(backend)?;
    let mut rows: Vec<StockRow> = from_layers
        .into_iter()
        .map(|row| StockRow {
            product_id: row.product_id,
            on_hand: Quantity::from_milli(row.on_hand),
            value_base: row.value_base,
        })
        .collect();
    for row in from_serials {
        let milli = row.units.checked_mul(UNIT_MILLI).ok_or_else(|| {
            StoreError::Backend("the stock of a serial product does not fit in a quantity".into())
        })?;
        rows.push(StockRow {
            product_id: row.product_id,
            on_hand: Quantity::from_milli(milli),
            value_base: row.value_base,
        });
    }
    rows.sort_by_key(|row| row.product_id);
    Ok(rows)
}
