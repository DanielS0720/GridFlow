//! FIFO layers, consumptions, serial items and serial movements, and the stock read from them.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use gridflow_core::Quantity;
use gridflow_store::{
    Consumption, CostAdjustment, CostChange, CostTarget, Direction, InventoryLayer,
    LaterConsumption, SerialItem, SerialMovement, SerialStatus, StockLeft, StockRow, StoreError,
};
use sqlx::error::ErrorKind;
use sqlx::{Executor, Sqlite, SqliteConnection, SqlitePool};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::operations::decode_line_no;
use crate::{MAX_YEAR, backend, corrupt, decode_date, encode_date, is_violation};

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
    id: Hyphenated,
    product_id: Hyphenated,
    operation_id: Hyphenated,
    line_no: i64,
    layer_date: String,
    qty_in: i64,
    cost_in: i64,
    qty_remaining: i64,
    cost_remaining: i64,
    active: bool,
}

impl LayerRow {
    fn into_layer(self) -> Result<InventoryLayer, StoreError> {
        Ok(InventoryLayer {
            id: self.id.into_uuid(),
            product_id: self.product_id.into_uuid(),
            operation_id: self.operation_id.into_uuid(),
            line_no: decode_line_no(self.line_no)?,
            date: decode_date(&self.layer_date)?,
            qty_in: Quantity::from_milli(self.qty_in),
            cost_in: self.cost_in,
            qty_remaining: Quantity::from_milli(self.qty_remaining),
            cost_remaining: self.cost_remaining,
            active: self.active,
        })
    }
}

struct SerialItemRow {
    id: Hyphenated,
    product_id: Hyphenated,
    serial: String,
    cost: i64,
    status: String,
}

impl SerialItemRow {
    fn into_item(self) -> Result<SerialItem, StoreError> {
        Ok(SerialItem {
            id: self.id.into_uuid(),
            product_id: self.product_id.into_uuid(),
            serial: self.serial,
            cost: self.cost,
            status: SerialStatus::from_key(&self.status)
                .ok_or_else(|| corrupt("serial status", &self.status, "unknown status"))?,
        })
    }
}

/// `through` beyond the last storable day reads every open layer, as every stored date is on or
/// before that day.
pub(crate) async fn open_layers<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    product_id: Uuid,
    through: NaiveDate,
) -> Result<Vec<InventoryLayer>, StoreError> {
    let last_day = NaiveDate::from_ymd_opt(MAX_YEAR, 12, 31).expect("a valid last day");
    let through = encode_date(through.min(last_day))?;
    sqlx::query_as!(
        LayerRow,
        r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                  operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                  layer_date AS "layer_date!", qty_in AS "qty_in!: i64", cost_in AS "cost_in!: i64",
                  qty_remaining AS "qty_remaining!: i64",
                  cost_remaining AS "cost_remaining!: i64", active AS "active!: bool"
           FROM inventory_layers
           WHERE product_id = ? AND active = 1 AND qty_remaining > 0 AND layer_date <= ?
           ORDER BY layer_date, id"#,
        product_id.hyphenated(),
        through
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LayerRow::into_layer)
    .collect()
}

pub(crate) async fn layers_for_operation<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<InventoryLayer>, StoreError> {
    sqlx::query_as!(
        LayerRow,
        r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                  operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                  layer_date AS "layer_date!", qty_in AS "qty_in!: i64", cost_in AS "cost_in!: i64",
                  qty_remaining AS "qty_remaining!: i64",
                  cost_remaining AS "cost_remaining!: i64", active AS "active!: bool"
           FROM inventory_layers WHERE operation_id = ? ORDER BY line_no, id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LayerRow::into_layer)
    .collect()
}

pub(crate) async fn layers_by_id(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<InventoryLayer>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut layers = Vec::with_capacity(ids.len());
    for id in ids {
        let row = sqlx::query_as!(
            LayerRow,
            r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                      operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                      layer_date AS "layer_date!", qty_in AS "qty_in!: i64",
                      cost_in AS "cost_in!: i64", qty_remaining AS "qty_remaining!: i64",
                      cost_remaining AS "cost_remaining!: i64", active AS "active!: bool"
               FROM inventory_layers WHERE id = ?"#,
            id.hyphenated()
        )
        .fetch_optional(&mut *conn)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?;
        layers.push(row.into_layer()?);
    }
    Ok(layers)
}

pub(crate) async fn insert_layer(
    conn: &mut SqliteConnection,
    layer: &InventoryLayer,
) -> Result<(), StoreError> {
    let layer_date = encode_date(layer.date)?;
    sqlx::query!(
        "INSERT INTO inventory_layers
             (id, product_id, operation_id, line_no, layer_date, qty_in, cost_in, qty_remaining,
              cost_remaining, active)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        layer.id.hyphenated(),
        layer.product_id.hyphenated(),
        layer.operation_id.hyphenated(),
        layer.line_no,
        layer_date,
        layer.qty_in.milli(),
        layer.cost_in,
        layer.qty_remaining.milli(),
        layer.cost_remaining,
        layer.active
    )
    .execute(&mut *conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    Ok(())
}

pub(crate) async fn update_layer(
    conn: &mut SqliteConnection,
    id: Uuid,
    qty_remaining: Quantity,
    cost_remaining: i64,
    active: bool,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE inventory_layers SET qty_remaining = ?, cost_remaining = ?, active = ?
         WHERE id = ?",
        qty_remaining.milli(),
        cost_remaining,
        active,
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn reprice_layer(
    conn: &mut SqliteConnection,
    id: Uuid,
    cost_in: i64,
    cost_remaining: i64,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE inventory_layers SET cost_in = ?, cost_remaining = ? WHERE id = ?",
        cost_in,
        cost_remaining,
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(range_write_error(LAYER_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_consumptions(
    conn: &mut SqliteConnection,
    rows: &[Consumption],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO inventory_consumptions (operation_id, line_no, layer_id, quantity, cost)
             VALUES (?, ?, ?, ?, ?)",
            row.operation_id.hyphenated(),
            row.line_no,
            row.layer_id.hyphenated(),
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
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<Consumption>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                  layer_id AS "layer_id!: Hyphenated", quantity AS "quantity!: i64",
                  cost AS "cost!: i64"
           FROM inventory_consumptions WHERE operation_id = ? ORDER BY line_no, layer_id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    rows.into_iter()
        .map(|row| {
            Ok(Consumption {
                operation_id: row.operation_id.into_uuid(),
                line_no: decode_line_no(row.line_no)?,
                layer_id: row.layer_id.into_uuid(),
                quantity: Quantity::from_milli(row.quantity),
                cost: row.cost,
            })
        })
        .collect()
}

/// `date` beyond the last storable day reads nothing, as no operation is dated after that day.
pub(crate) async fn later_consumptions<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    product_id: Uuid,
    date: NaiveDate,
) -> Result<Vec<LaterConsumption>, StoreError> {
    let last_day = NaiveDate::from_ymd_opt(MAX_YEAR, 12, 31).expect("a valid last day");
    let date = encode_date(date.min(last_day))?;
    sqlx::query!(
        r#"SELECT c.layer_id AS "layer_id!: Hyphenated", o.op_date AS "used_on!",
                  back.op_date AS "back_on?", c.quantity AS "quantity!: i64",
                  c.cost AS "cost!: i64"
           FROM inventory_layers l
           JOIN inventory_consumptions c ON c.layer_id = l.id
           JOIN operations o ON o.id = c.operation_id
           LEFT JOIN operations back ON back.cancels_id = o.id
           WHERE l.product_id = ? AND l.active = 1 AND l.qty_remaining > 0
                 AND ((o.status = 'active' AND o.op_date > ?)
                      OR (back.op_date > ? AND back.op_date > o.op_date))
           ORDER BY c.layer_id, o.op_date, c.operation_id, c.line_no"#,
        product_id.hyphenated(),
        date,
        date
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(LaterConsumption {
            layer_id: row.layer_id.into_uuid(),
            used_on: decode_date(&row.used_on)?,
            back_on: row.back_on.as_deref().map(decode_date).transpose()?,
            quantity: Quantity::from_milli(row.quantity),
            cost: row.cost,
        })
    })
    .collect()
}

pub(crate) async fn layer_last_moved<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    layer_id: Uuid,
) -> Result<Option<NaiveDate>, StoreError> {
    sqlx::query_scalar!(
        r#"SELECT MAX(CASE o.status WHEN 'active' THEN o.op_date ELSE back.op_date END)
                      AS "op_date?: String"
           FROM inventory_consumptions c JOIN operations o ON o.id = c.operation_id
           LEFT JOIN operations back ON back.cancels_id = o.id
           WHERE c.layer_id = ? AND (o.status = 'active' OR back.op_date > o.op_date)"#,
        layer_id.hyphenated()
    )
    .fetch_one(executor)
    .await
    .map_err(backend)?
    .as_deref()
    .map(decode_date)
    .transpose()
}

/// The target of a cost adjustment row, which has exactly one of a layer and a serial item.
fn decode_target(
    operation_id: Hyphenated,
    layer_id: Option<Hyphenated>,
    serial_item_id: Option<Hyphenated>,
) -> Result<CostTarget, StoreError> {
    match (layer_id, serial_item_id) {
        (Some(id), None) => Ok(CostTarget::Layer(id.into_uuid())),
        (None, Some(id)) => Ok(CostTarget::SerialItem(id.into_uuid())),
        _ => Err(corrupt(
            "cost adjustment",
            &operation_id.to_string(),
            "needs exactly one of a layer and a serial item",
        )),
    }
}

pub(crate) async fn cost_changes<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    product_id: Uuid,
) -> Result<Vec<CostChange>, StoreError> {
    sqlx::query!(
        r#"SELECT o.id AS "operation_id!: Hyphenated", a.layer_id AS "layer_id?: Hyphenated",
                  a.serial_item_id AS "serial_item_id?: Hyphenated",
                  o.op_date AS "changed_on!: String", back.op_date AS "back_on?: String",
                  a.amount AS "amount!: i64"
           FROM (SELECT adjusted.* FROM inventory_layers l
                 JOIN cost_adjustments adjusted ON adjusted.layer_id = l.id
                 WHERE l.product_id = ?1 AND l.active = 1 AND l.qty_remaining > 0
                 UNION ALL
                 SELECT adjusted.* FROM serial_items i
                 JOIN cost_adjustments adjusted ON adjusted.serial_item_id = i.id
                 WHERE i.product_id = ?1 AND i.status = 'in_stock') a
           JOIN operations o ON o.id = a.operation_id
           LEFT JOIN operations back ON back.cancels_id = o.id
           WHERE o.status = 'active' OR back.op_date > o.op_date
           ORDER BY o.id, a.layer_id, a.serial_item_id"#,
        product_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        Ok(CostChange {
            operation_id: row.operation_id.into_uuid(),
            target: decode_target(row.operation_id, row.layer_id, row.serial_item_id)?,
            changed_on: decode_date(&row.changed_on)?,
            back_on: row.back_on.as_deref().map(decode_date).transpose()?,
            amount: row.amount,
        })
    })
    .collect()
}

/// The items of a product whose serial is in `serials`, in that order, once each: for each serial
/// the live item (`in_stock` or `sold`) if there is one, else the newest item by id that is not
/// cancelled. Looked up one serial at a time, which keeps the order and the exact (byte for
/// byte) match without escaping the serials into a query.
pub(crate) async fn serial_items(
    conn: &mut SqliteConnection,
    product_id: Uuid,
    serials: &[String],
) -> Result<Vec<SerialItem>, StoreError> {
    let mut items: Vec<SerialItem> = Vec::new();
    for serial in serials {
        if items.iter().any(|item| &item.serial == serial) {
            continue;
        }
        let row = sqlx::query_as!(
            SerialItemRow,
            r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                      serial AS "serial!", cost AS "cost!: i64", status AS "status!"
               FROM serial_items
               WHERE product_id = ? AND serial = ? AND status <> 'cancelled'
               ORDER BY status IN ('in_stock', 'sold') DESC, id DESC
               LIMIT 1"#,
            product_id.hyphenated(),
            serial
        )
        .fetch_optional(&mut *conn)
        .await
        .map_err(backend)?;
        if let Some(row) = row {
            items.push(row.into_item()?);
        }
    }
    Ok(items)
}

pub(crate) async fn lock_serial_items(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<SerialItem>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        let row = sqlx::query_as!(
            SerialItemRow,
            r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                      serial AS "serial!", cost AS "cost!: i64", status AS "status!"
               FROM serial_items WHERE id = ?"#,
            id.hyphenated()
        )
        .fetch_optional(&mut *conn)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?;
        items.push(row.into_item()?);
    }
    Ok(items)
}

pub(crate) async fn insert_serial_item(
    conn: &mut SqliteConnection,
    item: &SerialItem,
) -> Result<(), StoreError> {
    // `ON CONFLICT DO NOTHING` names only the (product, serial) rule of the live items (in stock
    // or sold), so an id that already exists is still an error, and a taken serial is told apart
    // without failing the statement.
    let result = sqlx::query!(
        "INSERT INTO serial_items (id, product_id, serial, cost, status)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (product_id, serial) WHERE status IN ('in_stock', 'sold') DO NOTHING",
        item.id.hyphenated(),
        item.product_id.hyphenated(),
        item.serial,
        item.cost,
        item.status.key()
    )
    .execute(&mut *conn)
    .await
    .map_err(range_write_error(SERIAL_COST))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::Conflict("serial_taken"));
    }
    Ok(())
}

/// The error of changing a serial item's status or cost. The only unique rule an update can
/// break is the (product, serial) rule of the live items: making an item live while another live
/// item has its serial is `Conflict("serial_taken")`.
fn serial_status_error(error: sqlx::Error) -> StoreError {
    if is_violation(&error, ErrorKind::UniqueViolation) {
        StoreError::Conflict("serial_taken")
    } else {
        range_write_error(SERIAL_COST)(error)
    }
}

pub(crate) async fn set_serial_status(
    conn: &mut SqliteConnection,
    id: Uuid,
    status: SerialStatus,
    cost: Option<i64>,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE serial_items SET status = ?, cost = COALESCE(?, cost) WHERE id = ?",
        status.key(),
        cost,
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(serial_status_error)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_serial_movements(
    conn: &mut SqliteConnection,
    rows: &[SerialMovement],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO serial_movements (serial_item_id, operation_id, line_no, direction, cost)
             VALUES (?, ?, ?, ?, ?)",
            row.serial_item_id.hyphenated(),
            row.operation_id.hyphenated(),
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
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<SerialMovement>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT serial_item_id AS "serial_item_id!: Hyphenated",
                  operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                  direction AS "direction!", cost AS "cost!: i64"
           FROM serial_movements WHERE operation_id = ? ORDER BY line_no, serial_item_id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    rows.into_iter()
        .map(|row| {
            Ok(SerialMovement {
                serial_item_id: row.serial_item_id.into_uuid(),
                operation_id: row.operation_id.into_uuid(),
                line_no: decode_line_no(row.line_no)?,
                direction: Direction::from_key(&row.direction)
                    .ok_or_else(|| corrupt("direction", &row.direction, "unknown direction"))?,
                cost: row.cost,
            })
        })
        .collect()
}

/// One read per distinct id, in ascending order.
pub(crate) async fn serial_stock_dates(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut dates = BTreeMap::new();
    for id in ids {
        let latest = sqlx::query_scalar!(
            r#"SELECT MAX(CASE m.direction WHEN 'in' THEN o.op_date ELSE back.op_date END)
                          AS "op_date?: String"
               FROM serial_movements m JOIN operations o ON o.id = m.operation_id
               LEFT JOIN operations back ON back.cancels_id = o.id
               WHERE m.serial_item_id = ?
                     AND ((m.direction = 'in' AND o.status = 'active')
                          OR (m.direction = 'out' AND back.op_date > o.op_date))"#,
            id.hyphenated()
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(backend)?;
        if let Some(text) = latest.as_deref() {
            dates.insert(id, decode_date(text)?);
        }
    }
    Ok(dates)
}

pub(crate) async fn insert_cost_adjustments(
    conn: &mut SqliteConnection,
    rows: &[CostAdjustment],
) -> Result<(), StoreError> {
    for row in rows {
        let (layer_id, serial_item_id) = match row.target {
            CostTarget::Layer(id) => (Some(id.hyphenated()), None),
            CostTarget::SerialItem(id) => (None, Some(id.hyphenated())),
        };
        sqlx::query!(
            "INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
             VALUES (?, ?, ?, ?)",
            row.operation_id.hyphenated(),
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
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<CostAdjustment>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT operation_id AS "operation_id!: Hyphenated",
                  layer_id AS "layer_id?: Hyphenated",
                  serial_item_id AS "serial_item_id?: Hyphenated", amount AS "amount!: i64"
           FROM cost_adjustments WHERE operation_id = ?
           ORDER BY layer_id IS NULL, layer_id, serial_item_id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    rows.into_iter()
        .map(|row| {
            Ok(CostAdjustment {
                operation_id: row.operation_id.into_uuid(),
                target: decode_target(row.operation_id, row.layer_id, row.serial_item_id)?,
                amount: row.amount,
            })
        })
        .collect()
}

pub(crate) async fn serial_items_for_product<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    product_id: Uuid,
    status: Option<SerialStatus>,
) -> Result<Vec<SerialItem>, StoreError> {
    sqlx::query_as!(
        SerialItemRow,
        r#"SELECT id AS "id!: Hyphenated", product_id AS "product_id!: Hyphenated",
                  serial AS "serial!", cost AS "cost!: i64", status AS "status!"
           FROM serial_items
           WHERE product_id = ?1 AND (?2 IS NULL OR status = ?2)
           ORDER BY serial, id"#,
        product_id.hyphenated(),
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
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<StockLeft>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT line_no AS "line_no!: i64", serial AS "serial?: String",
                  quantity AS "quantity!: i64", loaded AS "loaded!: i64", cost AS "cost!: i64"
           FROM (SELECT l.line_no, NULL AS serial, l.qty_remaining AS quantity,
                        o.subtotal_base AS loaded, l.cost_remaining AS cost
                 FROM inventory_layers l
                 JOIN operation_lines o
                      ON o.operation_id = l.operation_id AND o.line_no = l.line_no
                 WHERE l.operation_id = ?1 AND l.active AND l.qty_remaining > 0
                 UNION ALL
                 SELECT m.line_no, i.serial, ?2, m.cost, i.cost
                 FROM serial_movements m JOIN serial_items i ON i.id = m.serial_item_id
                 WHERE m.operation_id = ?1 AND m.direction = 'in' AND i.status = 'in_stock')
           ORDER BY line_no, serial"#,
        operation_id.hyphenated(),
        UNIT_MILLI
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    rows.into_iter()
        .map(|row| {
            Ok(StockLeft {
                line_no: decode_line_no(row.line_no)?,
                serial: row.serial,
                quantity: Quantity::from_milli(row.quantity),
                loaded_base: row.loaded,
                cost_base: row.cost,
            })
        })
        .collect()
}

pub(crate) async fn product_exists<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<bool, StoreError> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM products WHERE id = ?) AS "exists!: bool""#,
        id.hyphenated()
    )
    .fetch_one(executor)
    .await
    .map_err(backend)
}

pub(crate) async fn stock(pool: &SqlitePool) -> Result<Vec<StockRow>, StoreError> {
    // A sum that does not fit in i64 makes SQLite fail the query instead of wrapping.
    let from_layers = sqlx::query!(
        r#"SELECT l.product_id AS "product_id!: Hyphenated",
                  COALESCE(SUM(CASE WHEN l.active THEN l.qty_remaining ELSE 0 END), 0)
                      AS "on_hand!: i64",
                  COALESCE(SUM(CASE WHEN l.active THEN l.cost_remaining ELSE 0 END), 0)
                      AS "value_base!: i64"
           FROM inventory_layers l JOIN products p ON p.id = l.product_id
           WHERE p.serial_tracked = 0
           GROUP BY l.product_id"#
    )
    .fetch_all(pool)
    .await
    .map_err(backend)?;
    let from_serials = sqlx::query!(
        r#"SELECT s.product_id AS "product_id!: Hyphenated",
                  COUNT(CASE WHEN s.status = 'in_stock' THEN 1 END) AS "units!: i64",
                  COALESCE(SUM(CASE WHEN s.status = 'in_stock' THEN s.cost ELSE 0 END), 0)
                      AS "value_base!: i64"
           FROM serial_items s JOIN products p ON p.id = s.product_id
           WHERE p.serial_tracked = 1
           GROUP BY s.product_id"#
    )
    .fetch_all(pool)
    .await
    .map_err(backend)?;
    let mut rows: Vec<StockRow> = from_layers
        .into_iter()
        .map(|row| StockRow {
            product_id: row.product_id.into_uuid(),
            on_hand: Quantity::from_milli(row.on_hand),
            value_base: row.value_base,
        })
        .collect();
    for row in from_serials {
        let milli = row.units.checked_mul(UNIT_MILLI).ok_or_else(|| {
            StoreError::Backend("the stock of a serial product does not fit in a quantity".into())
        })?;
        rows.push(StockRow {
            product_id: row.product_id.into_uuid(),
            on_hand: Quantity::from_milli(milli),
            value_base: row.value_base,
        });
    }
    rows.sort_by_key(|row| row.product_id);
    Ok(rows)
}
