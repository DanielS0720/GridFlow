//! Goods moving in and out of stock, for the operations that do it: purchases and inventory
//! adjustments put stock in, sales and inventory adjustments take it out, and a production order
//! does both, taking its inputs out and putting the finished goods in (spec §7.5 and §7.6).
//!
//! Stock out is planned in memory first ([`StockOut::take`]), so a later line of the same
//! operation takes from what the earlier ones left and a shortage fails before anything is
//! written; [`StockOut::write`] then stores everything once the entry is recorded.
//!
//! A stock-out takes only stock that existed on its own date (owner decision D1-A): layers dated
//! on or before it and serial units that came in by then. Goods that a cancellation brings back
//! exist again only from the date of that cancellation: until then they are held out of their
//! layer ([`HeldStock`]), although the layer already shows them. Later operations are never
//! recalculated; a stock-out that cannot be met on its date is refused.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use gridflow_core::{CoreError, Layer, Quantity, Take, split_paid, take_fifo};
use gridflow_store::{
    Consumption, Direction, HeldConsumption, InventoryLayer, Operation, Product, ProductKind,
    SerialItem, SerialMovement, SerialStatus,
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

/// The goods that later cancellations bring back to layers and that are not there yet on the date
/// of an operation, by layer: the quantity and its cost.
#[derive(Debug, Default)]
pub struct HeldStock(HashMap<Uuid, (Quantity, i64)>);

impl HeldStock {
    /// Reads what is held out of the open layers of each of `products` for an operation dated
    /// `date`, one query per product. The products must be locked first.
    pub async fn read(
        ctx: &mut PostingContext,
        products: &BTreeSet<Uuid>,
        date: NaiveDate,
    ) -> Result<Self, ApiError> {
        let mut rows = Vec::new();
        for product_id in products {
            rows.extend(ctx.tx.held_consumptions(*product_id, date).await?);
        }
        Self::on_or_after(&rows, date)
    }

    /// The most that `rows` hold out of each layer at once on any day from `date` on. Each row
    /// holds its goods from the day they were used until the day before they came back, so rows
    /// that do not overlap do not add up. Of the days that hold the same quantity, the one that
    /// holds the most cost counts.
    fn on_or_after(rows: &[HeldConsumption], date: NaiveDate) -> Result<Self, ApiError> {
        let mut changes: HashMap<Uuid, BTreeMap<NaiveDate, (Quantity, i64)>> = HashMap::new();
        for row in rows {
            let from = row.used_on.max(date);
            if row.back_on <= from {
                continue;
            }
            let days = changes.entry(row.layer_id).or_default();
            let taken = days.entry(from).or_insert((Quantity::ZERO, 0));
            taken.0 = taken.0.checked_add(row.quantity)?;
            taken.1 = checked_sum([taken.1, row.cost])?;
            let back = days.entry(row.back_on).or_insert((Quantity::ZERO, 0));
            back.0 = back.0.checked_sub(row.quantity)?;
            back.1 = checked_sum([back.1, -row.cost])?;
        }
        let mut held = HashMap::new();
        for (layer_id, days) in changes {
            let mut now = (Quantity::ZERO, 0);
            let mut most = now;
            for (quantity, cost) in days.into_values() {
                now = (now.0.checked_add(quantity)?, checked_sum([now.1, cost])?);
                most = most.max(now);
            }
            held.insert(layer_id, most);
        }
        Ok(HeldStock(held))
    }

    /// Whether some of the layer's goods are not back yet.
    pub fn holds(&self, layer_id: Uuid) -> bool {
        self.0.contains_key(&layer_id)
    }

    /// The part of `layer` an operation may take: what remains minus what is held. Nothing when
    /// more is held than remains, because operations dated after the cancellation already took
    /// goods it brought back. The cost is never below zero: a purchase discount recorded after
    /// the goods came back can leave the layer with less cost than the held goods had.
    pub fn free(&self, layer: &InventoryLayer) -> Result<Layer, ApiError> {
        let (quantity, cost) = self
            .0
            .get(&layer.id)
            .copied()
            .unwrap_or((Quantity::ZERO, 0));
        Ok(Layer {
            id: layer.id,
            qty_remaining: layer
                .qty_remaining
                .checked_sub(quantity)?
                .max(Quantity::ZERO),
            cost_remaining: checked_sum([layer.cost_remaining, -cost])?.max(0),
        })
    }
}

/// Takes `quantity` from what `held` leaves free of `layers`, oldest first, and leaves the layers
/// as they stand afterwards, so a later line of the same operation takes from what this one left.
/// Not enough stock is `409 insufficient_stock`, naming `product` and what is available.
fn take_from_layers(
    layers: &mut [InventoryLayer],
    held: &HeldStock,
    quantity: Quantity,
    product: &str,
) -> Result<Vec<Take>, ApiError> {
    let view: Vec<Layer> = layers
        .iter()
        .map(|layer| held.free(layer))
        .collect::<Result<_, _>>()?;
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
    /// What those layers show but later cancellations bring back only after `date`.
    held: HeldStock,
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
    /// (ids of `products`) that is neither a service nor serial-tracked, what later cancellations
    /// hold out of them, and the date each unit of `units` last came into stock.
    /// The products must be locked first, and `units` read after that lock.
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
        let held = HeldStock::read(ctx, &layers.keys().copied().collect(), date).await?;
        let unit_ids: Vec<Uuid> = units
            .values()
            .flat_map(|found| found.values().map(|item| item.id))
            .collect();
        let arrivals = ctx.tx.serial_stock_dates(&unit_ids).await?;
        Ok(StockOut {
            date,
            layers,
            held,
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
    /// the layers dated on or before the operation's date, without the goods held out of them
    /// (`409 insufficient_stock_at_date` when the open stock as a whole, held goods included,
    /// would cover it, `409 insufficient_stock` when not even that).
    ///
    /// **Invariant:** no layer is ever negative on any day `d`, so neither is the running stock.
    /// An operation counts on `d` when it is dated on or before `d` and is not cancelled on or
    /// before `d`. What a layer has on `d` is what it brought in minus the consumptions that
    /// count on `d`, which is at least what remains of it now minus what is held out of it on
    /// `d`: the consumptions that count on `d` are active ones, already taken off what remains,
    /// or cancelled ones, which are the held ones. A consumption dated `D` takes from a layer
    /// dated on or before `D` at most what remains minus the most held on any day from `D` on,
    /// so it leaves no such day below zero, and it changes no day before `D`. A cancellation
    /// that gives goods back changes no day before its own date, and one that takes a layer away
    /// is refused while goods are held out of it (`cancel`). The bound does not add back
    /// consumptions dated after `d`, so it can refuse goods that were there on `d` when later
    /// operations took them. Serial units follow the same rule: they go out only on or after
    /// the day they last came in or were brought back.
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
        let layers = self
            .layers
            .get_mut(&product.id)
            .ok_or_else(|| ApiError::Backend("layers of a product were not read".into()))?;
        let later = self
            .later
            .get(&product.id)
            .copied()
            .unwrap_or(Quantity::ZERO);
        let takes = match take_from_layers(layers, &self.held, quantity, &product.name) {
            Err(ApiError::InsufficientStock { product, available }) => {
                let mut total = later;
                for layer in layers.iter() {
                    total = total.checked_add(layer.qty_remaining)?;
                }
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

/// Checks that `item`, a unit in stock, came in or was brought back by a cancellation on or
/// before `date`, the date of the operation taking it out: `409 serial_unavailable_at_date` if
/// only later. `arrivals` is what [`gridflow_store::StoreTx::serial_stock_dates`] read for the
/// units.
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
        let first = take_from_layers(
            &mut layers,
            &HeldStock::default(),
            Quantity::from_milli(3000),
            "Cable",
        )
        .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].cost, 1500);
        let second = take_from_layers(
            &mut layers,
            &HeldStock::default(),
            Quantity::from_milli(4000),
            "Cable",
        )
        .unwrap();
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
        take_from_layers(
            &mut layers,
            &HeldStock::default(),
            Quantity::from_milli(1500),
            "USB cable",
        )
        .unwrap();
        let error = take_from_layers(
            &mut layers,
            &HeldStock::default(),
            Quantity::from_milli(1000),
            "USB cable",
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "insufficient stock for USB cable: 0.5 available"
        );
        assert_eq!(layers[0].qty_remaining, Quantity::from_milli(500));
    }

    fn day(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 11, day).unwrap()
    }

    fn held(used_on: u32, back_on: u32, qty_milli: i64, cost: i64) -> HeldConsumption {
        HeldConsumption {
            layer_id: Uuid::from_u128(1),
            used_on: day(used_on),
            back_on: day(back_on),
            quantity: Quantity::from_milli(qty_milli),
            cost,
        }
    }

    #[test]
    fn goods_are_held_from_their_use_until_the_day_before_they_are_back() {
        let free = |rows: &[HeldConsumption], from: u32| {
            let held = HeldStock::on_or_after(rows, day(from)).unwrap();
            let free = held.free(&layer(1, 10_000, 1000)).unwrap();
            (free.qty_remaining.milli(), free.cost_remaining)
        };
        let one = [held(5, 20, 4000, 390)];
        assert_eq!(free(&one, 1), (6000, 610), "a use after the date counts");
        assert_eq!(free(&one, 19), (6000, 610));
        assert_eq!(free(&one, 20), (10_000, 1000));
        assert_eq!(free(&[held(5, 5, 4000, 400)], 1), (10_000, 1000));

        let apart = [held(5, 10, 3000, 300), held(10, 20, 4000, 400)];
        assert_eq!(free(&apart, 1), (6000, 600), "they do not add up");
        let together = [held(5, 11, 3000, 300), held(10, 20, 4000, 400)];
        assert_eq!(free(&together, 1), (3000, 300));
        assert_eq!(free(&together, 11), (6000, 600));

        assert_eq!(free(&[held(5, 20, 4000, 1200)], 6), (6000, 0));
        assert_eq!(free(&[held(5, 20, 12_000, 900)], 6), (0, 100));
    }
}
