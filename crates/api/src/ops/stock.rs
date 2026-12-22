//! Goods moving in and out of stock, for the operations that do it: purchases and inventory
//! adjustments put stock in, sales and inventory adjustments take it out, and a production order
//! does both, taking its inputs out and putting the finished goods in (spec §7.5 and §7.6).
//!
//! Stock out is planned in memory first ([`StockOut::take`]), so a later line of the same
//! operation takes from what the earlier ones left and a shortage fails before anything is
//! written; [`StockOut::write`] then stores everything once the entry is recorded.
//!
//! A stock-out takes only stock that existed on its own date (owner decision D1-A): layers dated
//! on or before it and serial units that came in by then. Later operations are never
//! recalculated; a stock-out that cannot be met on its date is refused.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use gridflow_core::{CoreError, Layer, Quantity, Take, split_paid, take_fifo};
use gridflow_store::{
    Consumption, Direction, InventoryLayer, Operation, Product, ProductKind, SerialItem,
    SerialMovement, SerialStatus,
};
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::{PostingContext, checked_sum};

/// The serial items a request names, by product and serial number.
pub type Units = HashMap<Uuid, HashMap<String, SerialItem>>;

/// Whether a product's lines move goods in and out of stock: everything but services.
pub fn moves_stock(product: &Product) -> bool {
    product.kind != ProductKind::Service
}

/// Reads the serial items that exist among `serials_by_product`, one read per product in
/// ascending product id, as the lock order of [`gridflow_store::StoreTx`] asks. The products must
/// be locked first. For a serial with several items (one returned to the supplier or written off
/// and a new one) it holds the live item, else the newest by id: a caller asking whether a serial
/// is taken uses [`check_free`], not the mere presence of an item.
pub async fn read_units(
    ctx: &mut PostingContext,
    serials_by_product: &BTreeMap<Uuid, Vec<String>>,
) -> Result<Units, ApiError> {
    let mut units = Units::new();
    for (product_id, serials) in serials_by_product {
        if serials.is_empty() {
            continue;
        }
        let found = ctx.tx.serial_items(*product_id, serials).await?;
        units.insert(
            *product_id,
            found
                .into_iter()
                .map(|item| (item.serial.clone(), item))
                .collect(),
        );
    }
    Ok(units)
}

/// Whether `serial` of `product_id` is held by a live unit in `units`: one in stock or sold. A
/// unit that was returned to the supplier or written off does not hold it.
fn holds(units: &Units, product_id: Uuid, serial: &str) -> bool {
    units
        .get(&product_id)
        .and_then(|found| found.get(serial))
        .is_some_and(|item| item.status.is_live())
}

/// Checks that none of `serials`, which a line brings into stock for `product_id`, is held by a
/// live unit in `units`: `409 serial_taken` otherwise.
pub fn check_free<'a>(
    units: &Units,
    product_id: Uuid,
    serials: impl IntoIterator<Item = &'a String>,
) -> Result<(), ApiError> {
    if serials
        .into_iter()
        .any(|serial| holds(units, product_id, serial))
    {
        return Err(ApiError::Conflict("serial_taken"));
    }
    Ok(())
}

/// Takes `quantity` from `layers`, oldest first, and leaves the layers as they stand afterwards,
/// so a later line of the same operation takes from what this one left. Not enough stock is
/// `409 insufficient_stock`, naming `product` and what is available.
fn take_from_layers(
    layers: &mut [InventoryLayer],
    quantity: Quantity,
    product: &str,
) -> Result<Vec<Take>, ApiError> {
    let view: Vec<Layer> = layers
        .iter()
        .map(|layer| Layer {
            id: layer.id,
            qty_remaining: layer.qty_remaining,
            cost_remaining: layer.cost_remaining,
        })
        .collect();
    let takes = match take_fifo(&view, quantity) {
        Err(CoreError::InsufficientStock { available }) => {
            return Err(ApiError::InsufficientStock {
                product: product.to_owned(),
                available,
            });
        }
        other => other?,
    };
    for take in &takes {
        let layer = layers
            .iter_mut()
            .find(|layer| layer.id == take.layer_id)
            .ok_or_else(|| ApiError::Backend("take_fifo returned an unknown layer".into()))?;
        layer.qty_remaining = layer.qty_remaining.checked_sub(take.qty)?;
        layer.cost_remaining = layer
            .cost_remaining
            .checked_sub(take.cost)
            .ok_or(CoreError::Overflow)?;
    }
    Ok(takes)
}

/// What an operation's lines take out of stock: FIFO consumptions of the open layers of
/// products without serial numbers, and the named units of serial-tracked products.
pub struct StockOut {
    /// The operation's date: nothing that came in after it can go out.
    date: NaiveDate,
    /// The open layers dated on or before `date`, by product.
    layers: HashMap<Uuid, Vec<InventoryLayer>>,
    /// What the open layers dated after `date` hold, by product: stock that exists today but
    /// not on `date`, which only tells `insufficient_stock_at_date` from `insufficient_stock`.
    later: HashMap<Uuid, Quantity>,
    /// The date each serial unit read last came into stock.
    arrivals: BTreeMap<Uuid, NaiveDate>,
    consumptions: Vec<Consumption>,
    movements: Vec<SerialMovement>,
    taken_units: Vec<Uuid>,
    touched: BTreeSet<Uuid>,
}

impl StockOut {
    /// Reads, for an operation dated `date`, the open layers of every product among `wanted`
    /// (ids of `products`) that is neither a service nor serial-tracked, and the date each unit
    /// of `units` last came into stock. The products must be locked first, and `units` read
    /// after that lock.
    pub async fn read(
        ctx: &mut PostingContext,
        products: &HashMap<Uuid, Product>,
        wanted: impl IntoIterator<Item = Uuid>,
        units: &Units,
        date: NaiveDate,
    ) -> Result<Self, ApiError> {
        let mut layers: HashMap<Uuid, Vec<InventoryLayer>> = HashMap::new();
        let mut later: HashMap<Uuid, Quantity> = HashMap::new();
        for id in wanted {
            let product = products
                .get(&id)
                .ok_or_else(|| ApiError::Backend("a product was not read".into()))?;
            if moves_stock(product) && !product.serial_tracked && !layers.contains_key(&id) {
                let mut after = Quantity::ZERO;
                for layer in ctx.tx.open_layers(id, NaiveDate::MAX).await? {
                    if layer.date > date {
                        after = after.checked_add(layer.qty_remaining)?;
                    }
                }
                later.insert(id, after);
                layers.insert(id, ctx.tx.open_layers(id, date).await?);
            }
        }
        let unit_ids: Vec<Uuid> = units
            .values()
            .flat_map(|found| found.values().map(|item| item.id))
            .collect();
        let arrivals = ctx.tx.serial_stock_dates(&unit_ids).await?;
        Ok(StockOut {
            date,
            layers,
            later,
            arrivals,
            consumptions: Vec::new(),
            movements: Vec::new(),
            taken_units: Vec::new(),
            touched: BTreeSet::new(),
        })
    }

    /// Takes one line's goods out of stock and returns their cost in the base currency: nothing
    /// for a service; for a serial-tracked product the cost of each named unit, which must be in
    /// `units` and in stock (`409 serial_unavailable`) and have come in on or before the
    /// operation's date (`409 serial_unavailable_at_date`); otherwise `quantity` taken FIFO from
    /// the layers dated on or before the operation's date (`409 insufficient_stock_at_date` when
    /// the open stock as a whole would cover it, `409 insufficient_stock` when not even that).
    ///
    /// **Invariant:** every consumption takes only from layers dated on or before it, so the
    /// running stock is never negative on any date: for every day `d`, what the layers dated on
    /// or before `d` brought in, minus what the consumptions of operations dated on or before
    /// `d` took, is at least zero, because each of those consumptions took from one of those
    /// layers and no layer gives more than it holds. The same holds for serial units, which go
    /// out only on or after the day they last came in.
    pub fn take(
        &mut self,
        units: &Units,
        op_id: Uuid,
        line_no: i32,
        product: &Product,
        quantity: Quantity,
        serials: &[String],
    ) -> Result<i64, ApiError> {
        if !moves_stock(product) {
            return Ok(0);
        }
        if product.serial_tracked {
            let mut costs = Vec::with_capacity(serials.len());
            for serial in serials {
                let item = units
                    .get(&product.id)
                    .and_then(|found| found.get(serial))
                    .filter(|item| item.status == SerialStatus::InStock)
                    .ok_or(ApiError::Conflict("serial_unavailable"))?;
                check_arrival(&self.arrivals, item, self.date)?;
                costs.push(item.cost);
                self.taken_units.push(item.id);
                self.movements.push(SerialMovement {
                    serial_item_id: item.id,
                    operation_id: op_id,
                    line_no,
                    direction: Direction::Out,
                    cost: item.cost,
                });
            }
            return checked_sum(costs);
        }
        let available = self
            .layers
            .get_mut(&product.id)
            .ok_or_else(|| ApiError::Backend("layers of a product were not read".into()))?;
        let later = self
            .later
            .get(&product.id)
            .copied()
            .unwrap_or(Quantity::ZERO);
        let takes = match take_from_layers(available, quantity, &product.name) {
            Err(ApiError::InsufficientStock { product, available }) => {
                let total = available.checked_add(later)?;
                return Err(if total >= quantity {
                    ApiError::InsufficientStockAtDate {
                        product,
                        date: self.date,
                        available,
                    }
                } else {
                    ApiError::InsufficientStock {
                        product,
                        available: total,
                    }
                });
            }
            other => other?,
        };
        for take in &takes {
            self.touched.insert(take.layer_id);
            self.consumptions.push(Consumption {
                operation_id: op_id,
                line_no,
                layer_id: take.layer_id,
                quantity: take.qty,
                cost: take.cost,
            });
        }
        checked_sum(takes.iter().map(|take| take.cost))
    }

    /// Writes what was taken: the layers left (ascending id), the consumptions, the taken units
    /// with `status` and their `out` movements. Call it after the operation is recorded.
    pub async fn write(
        self,
        ctx: &mut PostingContext,
        status: SerialStatus,
    ) -> Result<(), ApiError> {
        let mut used: Vec<&InventoryLayer> = self
            .layers
            .values()
            .flatten()
            .filter(|layer| self.touched.contains(&layer.id))
            .collect();
        used.sort_by_key(|layer| layer.id);
        for layer in used {
            ctx.tx
                .update_layer(
                    layer.id,
                    layer.qty_remaining,
                    layer.cost_remaining,
                    layer.active,
                )
                .await?;
        }
        if !self.consumptions.is_empty() {
            ctx.tx.insert_consumptions(&self.consumptions).await?;
        }
        for id in self.taken_units {
            ctx.tx.set_serial_status(id, status, None).await?;
        }
        if !self.movements.is_empty() {
            ctx.tx.insert_serial_movements(&self.movements).await?;
        }
        Ok(())
    }
}

/// Checks that `item`, a unit in stock, came in on or before `date`, the date of the operation
/// taking it out: `409 serial_unavailable_at_date` if it came in only later. `arrivals` is what
/// [`gridflow_store::StoreTx::serial_stock_dates`] read for the units.
pub fn check_arrival(
    arrivals: &BTreeMap<Uuid, NaiveDate>,
    item: &SerialItem,
    date: NaiveDate,
) -> Result<(), ApiError> {
    let arrived = arrivals
        .get(&item.id)
        .ok_or_else(|| ApiError::Backend("a serial unit in stock never came in".into()))?;
    if *arrived > date {
        return Err(ApiError::SerialUnavailableAtDate {
            serial: item.serial.clone(),
            date,
        });
    }
    Ok(())
}

/// Puts one line's goods into stock, worth `value` in the base currency: a layer of `quantity`,
/// or, with `serials`, one in-stock unit per serial number with `value` split evenly over them.
/// The product must be locked. Returns the `in` movements of the new units, for the caller to
/// write together with those of its other lines.
pub async fn add_stock(
    ctx: &mut PostingContext,
    op: &Operation,
    line_no: i32,
    product_id: Uuid,
    quantity: Quantity,
    value: i64,
    serials: &[String],
) -> Result<Vec<SerialMovement>, ApiError> {
    if serials.is_empty() {
        ctx.tx
            .insert_layer(&InventoryLayer {
                id: Uuid::now_v7(),
                product_id,
                operation_id: op.id,
                line_no,
                date: op.date,
                qty_in: quantity,
                cost_in: value,
                qty_remaining: quantity,
                cost_remaining: value,
                active: true,
            })
            .await?;
        return Ok(Vec::new());
    }
    let costs = split_paid(value, &vec![1; serials.len()])?;
    let mut movements = Vec::with_capacity(serials.len());
    for (serial, cost) in serials.iter().zip(costs) {
        let item = SerialItem {
            id: Uuid::now_v7(),
            product_id,
            serial: serial.clone(),
            cost,
            status: SerialStatus::InStock,
        };
        ctx.tx.insert_serial_item(&item).await?;
        movements.push(SerialMovement {
            serial_item_id: item.id,
            operation_id: op.id,
            line_no,
            direction: Direction::In,
            cost,
        });
    }
    Ok(movements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn layer(id: u128, qty_milli: i64, cost: i64) -> InventoryLayer {
        InventoryLayer {
            id: Uuid::from_u128(id),
            product_id: Uuid::from_u128(100),
            operation_id: Uuid::from_u128(200),
            line_no: 0,
            date: NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
            qty_in: Quantity::from_milli(qty_milli),
            cost_in: cost,
            qty_remaining: Quantity::from_milli(qty_milli),
            cost_remaining: cost,
            active: true,
        }
    }

    #[test]
    fn a_second_take_continues_where_the_first_stopped() {
        let mut layers = vec![layer(1, 5000, 2500), layer(2, 10_000, 12_000)];
        let first = take_from_layers(&mut layers, Quantity::from_milli(3000), "Cable").unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].cost, 1500);
        let second = take_from_layers(&mut layers, Quantity::from_milli(4000), "Cable").unwrap();
        let taken: Vec<(Uuid, i64, i64)> = second
            .iter()
            .map(|take| (take.layer_id, take.qty.milli(), take.cost))
            .collect();
        assert_eq!(
            taken,
            vec![
                (Uuid::from_u128(1), 2000, 1000),
                (Uuid::from_u128(2), 2000, 2400)
            ]
        );
        assert_eq!(layers[0].qty_remaining, Quantity::ZERO);
        assert_eq!(layers[0].cost_remaining, 0);
        assert_eq!(layers[1].qty_remaining, Quantity::from_milli(8000));
        assert_eq!(layers[1].cost_remaining, 9600);
    }

    #[test]
    fn asking_for_more_than_what_the_earlier_takes_left_names_the_product() {
        let mut layers = vec![layer(1, 2000, 100)];
        take_from_layers(&mut layers, Quantity::from_milli(1500), "USB cable").unwrap();
        let error =
            take_from_layers(&mut layers, Quantity::from_milli(1000), "USB cable").unwrap_err();
        assert_eq!(
            error.to_string(),
            "insufficient stock for USB cable: 0.5 available"
        );
        assert_eq!(layers[0].qty_remaining, Quantity::from_milli(500));
    }
}
