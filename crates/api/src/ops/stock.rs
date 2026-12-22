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
//! exist again only from the date of that cancellation, and a stock-out leaves enough for every
//! later day ([`Reserved`]). Later operations are never recalculated; a stock-out that cannot be
//! met on its date is refused.
//!
//! A cost correction ([`crate::ops::cost_correction`]) changes what goods cost from its own date
//! on, so goods it touched cannot always leave before that date: see [`CostChanges`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use gridflow_core::{CoreError, Layer, Quantity, Take, split_paid, take_fifo};
use gridflow_store::{
    Consumption, CostCorrection, CostTarget, Direction, InventoryLayer, LaterConsumption,
    Operation, Product, ProductKind, SerialItem, SerialMovement, SerialStatus,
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

/// When cost corrections changed what the open layers and the units in stock of some products
/// cost. A correction counts from its own date until the day before its cancellation.
#[derive(Debug, Default)]
pub struct CostChanges(HashMap<CostTarget, CostDates>);

#[derive(Debug)]
struct CostDates {
    /// The latest day the cost changed: a correction, or the cancellation of one.
    last: NaiveDate,
    /// The latest day it went up, by a correction or by cancelling one that had lowered it.
    raised: Option<NaiveDate>,
    /// The latest correction still active.
    newest: Option<Uuid>,
}

impl CostChanges {
    /// Reads the corrections of the goods of `products`, one query per product, except the ones
    /// `besides` made. The products must be locked first.
    pub async fn read(
        ctx: &mut PostingContext,
        products: &[Uuid],
        besides: Option<Uuid>,
    ) -> Result<Self, ApiError> {
        let mut changes = CostChanges::default();
        for product_id in products {
            for row in ctx.tx.cost_corrections(*product_id).await? {
                if Some(row.operation_id) != besides {
                    changes.add(&row);
                }
            }
        }
        Ok(changes)
    }

    fn add(&mut self, row: &CostCorrection) {
        let day = row.back_on.unwrap_or(row.corrected_on);
        let went_up = if row.back_on.is_some() {
            row.amount > 0
        } else {
            row.amount < 0
        };
        let raised = went_up.then_some(day);
        let newest = row.back_on.is_none().then_some(row.operation_id);
        let dates = self.0.entry(row.target).or_insert(CostDates {
            last: day,
            raised,
            newest,
        });
        dates.last = dates.last.max(day);
        dates.raised = dates.raised.max(raised);
        dates.newest = dates.newest.max(newest);
    }

    /// Checks that the cost of `target`, goods of `product`, did not change after `date`:
    /// `409 insufficient_stock_at_date` otherwise. For what would give a wrong value to the days
    /// in between: another correction or its cancellation, and taking out a serial unit, whose
    /// whole cost leaves with it.
    pub fn check(
        &self,
        target: CostTarget,
        product: &str,
        date: NaiveDate,
    ) -> Result<(), ApiError> {
        match self.0.get(&target) {
            Some(dates) if dates.last > date => Err(none_at_date(product, date)),
            _ => Ok(()),
        }
    }

    /// Whether a correction recorded after `operation_id` is active on `target`.
    pub fn corrected_since(&self, target: CostTarget, operation_id: Uuid) -> bool {
        self.0
            .get(&target)
            .is_some_and(|dates| dates.newest > Some(operation_id))
    }
}

/// `409 insufficient_stock_at_date` for goods of `product` that are there but cannot be used on
/// `date`.
pub fn none_at_date(product: &str, date: NaiveDate) -> ApiError {
    ApiError::InsufficientStockAtDate {
        product: product.to_owned(),
        date,
        available: Quantity::ZERO,
    }
}

/// What must stay in layers for the days after an operation, by layer: how much less than what
/// remains now an operation may take, in quantity and cost.
///
/// What a layer had on a day `d` is what remains of it now, plus the active consumptions dated
/// after `d`, minus the ones that counted on `d` and were cancelled later. An operation dated `D`
/// lowers every day from `D` on, so it may take only the lowest of them, "after everything"
/// (what remains now) included.
///
/// A layer whose cost was corrected follows two more rules, so that no day shows it with a
/// negative value (see [`Reserved::free`]).
#[derive(Debug, Default)]
pub struct Reserved {
    binding: HashMap<Uuid, (Quantity, i64)>,
    /// How far below what remains now the cost of a layer is on its cheapest day.
    cheapest: HashMap<Uuid, i64>,
    /// The layers whose cost a correction changed.
    corrected: HashSet<Uuid>,
    /// Those of them whose cost went up after the operation's date.
    raised_later: HashSet<Uuid>,
}

impl Reserved {
    /// Reads what is reserved of the open layers of each of `products` for an operation dated
    /// `date`, one query per product. The products must be locked first.
    pub async fn read(
        ctx: &mut PostingContext,
        products: &BTreeSet<Uuid>,
        date: NaiveDate,
    ) -> Result<Self, ApiError> {
        let mut rows = Vec::new();
        for product_id in products {
            rows.extend(ctx.tx.later_consumptions(*product_id, date).await?);
        }
        let mut reserved = Self::compute(&rows, date)?;
        let products: Vec<Uuid> = products.iter().copied().collect();
        let changes = CostChanges::read(ctx, &products, None).await?;
        for (target, dates) in changes.0 {
            if let CostTarget::Layer(id) = target {
                reserved.corrected.insert(id);
                if dates.raised > Some(date) {
                    reserved.raised_later.insert(id);
                }
            }
        }
        Ok(reserved)
    }

    /// Finds the binding day of each layer, the one with the lowest quantity from `date` on, and
    /// keeps how far it is below what remains now. Only `date` and the days when goods leave or
    /// come back are looked at. When "after everything" ties, it wins and nothing is reserved, so
    /// an operation that empties a layer takes exactly its remaining cost. Between other days
    /// that tie, the one with the lowest cost wins.
    ///
    /// Costs are rounded to the cent when goods leave, so a tied day can end with no goods and a
    /// cent of value. Example: a layer of 3 worth 1.00; two sales of 1 (0.33 and 0.34) in a closed
    /// month, brought back on Nov 15 and Dec 20; a sale of 1 (0.33) on Dec 25. On Nov 16 the layer
    /// has 2 worth 0.66 and after everything 2 worth 0.67. An exit of 2 dated Nov 16 takes 0.67,
    /// so from then to Dec 19 the layer shows 0 worth -0.01, and it ends at 0 worth 0.
    fn compute(rows: &[LaterConsumption], date: NaiveDate) -> Result<Self, ApiError> {
        // How each day changes what the layer has, and, under `date`, how it stands then compared
        // with what remains now.
        let mut layers: HashMap<Uuid, BTreeMap<NaiveDate, (Quantity, i64)>> = HashMap::new();
        for row in rows {
            let goods = (row.quantity, row.cost);
            let gone = (Quantity::ZERO.checked_sub(row.quantity)?, -row.cost);
            let days = layers.entry(row.layer_id).or_default();
            let mut change = |day: NaiveDate, (quantity, cost): (Quantity, i64)| {
                let total = days.entry(day).or_insert((Quantity::ZERO, 0));
                *total = (
                    total.0.checked_add(quantity)?,
                    checked_sum([total.1, cost])?,
                );
                Ok::<(), ApiError>(())
            };
            match row.back_on {
                None if row.used_on > date => {
                    change(date, goods)?;
                    change(row.used_on, gone)?;
                }
                Some(back_on) if back_on > date.max(row.used_on) => {
                    change(row.used_on.max(date), gone)?;
                    change(back_on, goods)?;
                }
                _ => {}
            }
        }
        let mut reserved = Reserved::default();
        for (layer_id, days) in layers {
            let mut now = (Quantity::ZERO, 0);
            let mut lowest = now;
            let mut cheapest = 0;
            for (quantity, cost) in days.into_values() {
                now = (now.0.checked_add(quantity)?, checked_sum([now.1, cost])?);
                cheapest = cheapest.min(now.1);
                if now.0 < Quantity::ZERO {
                    lowest = lowest.min(now);
                }
            }
            if lowest.0 < Quantity::ZERO {
                let binding = (Quantity::ZERO.checked_sub(lowest.0)?, -lowest.1);
                reserved.binding.insert(layer_id, binding);
            }
            if cheapest < 0 {
                reserved.cheapest.insert(layer_id, -cheapest);
            }
        }
        Ok(reserved)
    }

    /// The part of `layer` an operation may take: what it had on its binding day.
    ///
    /// The cost stays within `0..=cost_remaining`. A purchase discount changes the cost of a
    /// layer but not that of consumptions already recorded, so on the binding day the formula can
    /// give less than nothing or, when a discount is cancelled or goods left at another cost,
    /// more than what remains.
    ///
    /// The clamp keeps the total exact, but until the goods come back the layer can show a value
    /// that does not match its quantity, by up to the discount and not just a cent. Example: a
    /// layer of 10 worth 1000, 4 of them away at 400 until Dec 20, and a discount of 700 on
    /// Dec 21. The formula gives 300 - 400, so an exit of the 6 free ones costs 0: from its date
    /// to Dec 19 the layer shows 0 pieces worth 600, and from Dec 21 on 4 pieces worth 300.
    ///
    /// A layer with a corrected cost follows two more rules:
    ///
    /// - If its cost went up after the operation's date it gives nothing: before that day the
    ///   layer was not worth what its goods would take out of it.
    /// - What it gives costs at most what the layer had on its cheapest day from the date on.
    ///   Goods that left before a correction come back at their old cost, so that is not always
    ///   the binding day. If the goods it would give are all that remains, it gives nothing
    ///   instead: the rest of the cost would stay in a layer without goods.
    ///
    /// With both, no exit makes the layer's value negative on any day: from the operation's date on
    /// corrections only lower its cost, so on each day it is at least what remains now plus the
    /// consumptions' difference, and the exit takes at most the lowest of those.
    pub fn free(&self, layer: &InventoryLayer) -> Result<Layer, ApiError> {
        let mut free = self.free_goods(layer)?;
        let nothing = Layer {
            id: layer.id,
            qty_remaining: Quantity::ZERO,
            cost_remaining: 0,
        };
        if self.raised_later.contains(&layer.id) {
            return Ok(nothing);
        }
        if self.corrected.contains(&layer.id) {
            let below = self.cheapest.get(&layer.id).copied().unwrap_or(0);
            let cheapest = checked_sum([layer.cost_remaining, -below])?.max(0);
            if free.cost_remaining > cheapest {
                if free.qty_remaining == layer.qty_remaining {
                    return Ok(nothing);
                }
                free.cost_remaining = cheapest;
            }
        }
        Ok(free)
    }

    /// What is free of `layer` by its binding day alone.
    fn free_goods(&self, layer: &InventoryLayer) -> Result<Layer, ApiError> {
        let (quantity, cost) = self
            .binding
            .get(&layer.id)
            .copied()
            .unwrap_or((Quantity::ZERO, 0));
        Ok(Layer {
            id: layer.id,
            qty_remaining: layer
                .qty_remaining
                .checked_sub(quantity)?
                .max(Quantity::ZERO),
            cost_remaining: checked_sum([layer.cost_remaining, -cost])?
                .clamp(0, layer.cost_remaining),
        })
    }
}

/// Takes `quantity` from what `reserved` leaves free of `layers`, oldest first, and leaves the
/// layers as they stand afterwards, so a later line of the same operation takes from what this
/// one left.
/// Not enough stock is `409 insufficient_stock`, naming `product` and what is available.
fn take_from_layers(
    layers: &mut [InventoryLayer],
    reserved: &Reserved,
    quantity: Quantity,
    product: &str,
) -> Result<Vec<Take>, ApiError> {
    let view: Vec<Layer> = layers
        .iter()
        .map(|layer| reserved.free(layer))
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
    /// What of those layers must stay for the days from `date` on.
    reserved: Reserved,
    /// What the open layers dated after `date` hold, by product: stock that exists today but
    /// not on `date`, which only tells `insufficient_stock_at_date` from `insufficient_stock`.
    later: HashMap<Uuid, Quantity>,
    /// The date each serial unit read last came into stock.
    arrivals: BTreeMap<Uuid, NaiveDate>,
    /// When corrections changed the cost of those units.
    unit_costs: CostChanges,
    consumptions: Vec<Consumption>,
    movements: Vec<SerialMovement>,
    taken_units: Vec<Uuid>,
    touched: BTreeSet<Uuid>,
}

impl StockOut {
    /// Reads, for an operation dated `date`, the open layers of every product among `wanted`
    /// (ids of `products`) that is neither a service nor serial-tracked, what of them must
    /// stay for later days, and the date each unit of `units` last came into stock.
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
        let reserved = Reserved::read(ctx, &layers.keys().copied().collect(), date).await?;
        let unit_ids: Vec<Uuid> = units
            .values()
            .flat_map(|found| found.values().map(|item| item.id))
            .collect();
        let arrivals = ctx.tx.serial_stock_dates(&unit_ids).await?;
        let tracked: Vec<Uuid> = units.keys().copied().collect();
        let unit_costs = CostChanges::read(ctx, &tracked, None).await?;
        Ok(StockOut {
            date,
            layers,
            reserved,
            later,
            arrivals,
            unit_costs,
            consumptions: Vec::new(),
            movements: Vec::new(),
            taken_units: Vec::new(),
            touched: BTreeSet::new(),
        })
    }

    /// Takes one line's goods out of stock and returns their cost in the base currency: nothing
    /// for a service; for a serial-tracked product the cost of each named unit, which must be in
    /// `units` and in stock (`409 serial_unavailable`) and have come in on or before the
    /// operation's date (`409 serial_unavailable_at_date`), with no change of its cost after that
    /// date (`409 insufficient_stock_at_date`); otherwise `quantity` taken FIFO from
    /// the layers dated on or before the operation's date, each at most what it had
    /// on every day from then on (`409 insufficient_stock_at_date` when the open stock as a whole
    /// would cover it, `409 insufficient_stock` when not even that).
    ///
    /// **Invariant:** no layer is ever negative on any day `d`, so neither is the running stock.
    /// An operation counts on `d` when it is dated on or before `d` and is not cancelled on or
    /// before `d`. What a layer has on `d` is what remains of it now, plus the active
    /// consumptions dated after `d`, minus the ones that count on `d` and were cancelled later.
    /// A consumption dated `D` lowers every day from `D` on by the same quantity and no day
    /// before, and it takes from a layer dated on or before `D` at most the lowest of those days
    /// ([`Reserved`]), so none goes below zero, and one more would take that day below zero. A
    /// cancellation that gives goods back only raises days from its own date on, and one that
    /// takes a layer away is refused while some day from its date on has goods of it away
    /// (`cancel`). Serial units go out only on or after the day they last came in or were
    /// brought back.
    ///
    /// The rule is about each layer, not the product's total: when one layer's goods come back
    /// later and another's leave later, the total can cover a quantity on every day that no
    /// layer can give, and it is refused, as recorded consumptions are never moved to other
    /// layers.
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
                let target = CostTarget::SerialItem(item.id);
                self.unit_costs.check(target, &product.name, self.date)?;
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
        let takes = match take_from_layers(layers, &self.reserved, quantity, &product.name) {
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
            &Reserved::default(),
            Quantity::from_milli(3000),
            "Cable",
        )
        .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].cost, 1500);
        let second = take_from_layers(
            &mut layers,
            &Reserved::default(),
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
            &Reserved::default(),
            Quantity::from_milli(1500),
            "USB cable",
        )
        .unwrap();
        let error = take_from_layers(
            &mut layers,
            &Reserved::default(),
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

    fn used(used_on: u32, back_on: Option<u32>, qty_milli: i64, cost: i64) -> LaterConsumption {
        LaterConsumption {
            layer_id: Uuid::from_u128(1),
            used_on: day(used_on),
            back_on: back_on.map(day),
            quantity: Quantity::from_milli(qty_milli),
            cost,
        }
    }

    fn free(rows: &[LaterConsumption], from: u32) -> (i64, i64) {
        let reserved = Reserved::compute(rows, day(from)).unwrap();
        let free = reserved.free(&layer(1, 10_000, 1000)).unwrap();
        (free.qty_remaining.milli(), free.cost_remaining)
    }

    #[test]
    fn goods_that_come_back_later_are_away_from_their_use_until_the_day_before() {
        let one = [used(5, Some(20), 4000, 390)];
        assert_eq!(free(&one, 1), (6000, 610), "a use after the date counts");
        assert_eq!(free(&one, 19), (6000, 610));
        assert_eq!(free(&one, 20), (10_000, 1000));
        assert_eq!(free(&[used(5, Some(5), 4000, 400)], 1), (10_000, 1000));

        let apart = [used(5, Some(10), 3000, 300), used(10, Some(20), 4000, 400)];
        assert_eq!(free(&apart, 1), (6000, 600), "they do not add up");
        let together = [used(5, Some(11), 3000, 300), used(10, Some(20), 4000, 400)];
        assert_eq!(free(&together, 1), (3000, 300));
        assert_eq!(free(&together, 11), (6000, 600));
    }

    #[test]
    fn goods_that_leave_later_were_still_there() {
        let away = used(5, Some(20), 4000, 390);
        assert_eq!(free(&[used(25, None, 6000, 600)], 6), (10_000, 1000));
        assert_eq!(
            free(&[away.clone(), used(25, None, 6000, 600)], 6),
            (10_000, 1000),
            "12 on the date, 16 when the goods are back, 10 at the end"
        );
        assert_eq!(
            free(&[away.clone(), used(25, None, 3000, 300)], 6),
            (9000, 910)
        );
        assert_eq!(
            free(&[away.clone(), used(15, None, 3000, 300)], 6),
            (6000, 610),
            "the lowest day is the 15th, not the date"
        );
        assert_eq!(
            free(&[away, used(25, None, 4000, 400)], 6),
            (10_000, 1000),
            "a tie takes the cost that remains"
        );
    }

    #[test]
    fn the_cost_of_the_binding_day_stays_within_what_remains() {
        assert_eq!(free(&[used(5, Some(20), 4000, 1200)], 6), (6000, 0));
        let dear = [used(5, Some(20), 4000, 100), used(25, None, 3000, 900)];
        assert_eq!(free(&dear, 6), (9000, 1000));
    }
}
