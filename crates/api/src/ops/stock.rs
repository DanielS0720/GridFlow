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
//! A purchase discount ([`crate::ops::discount`]) and a cost correction
//! ([`crate::ops::cost_correction`]) change what goods cost from their own date on, so the goods
//! they touched cannot leave before that date: see [`CostChanges`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use gridflow_core::{CoreError, Layer, Quantity, Take, split_paid, take_fifo};
use gridflow_store::{
    Consumption, CostChange, CostTarget, Direction, InventoryLayer, LaterConsumption, Operation,
    Product, ProductKind, SerialItem, SerialMovement, SerialStatus,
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

/// The purchase discounts and cost corrections that changed what the open layers and the units in
/// stock of some products cost. Each counts from its own date until the day before its
/// cancellation. No goods have both: only a purchase is discounted, and only an opening corrected.
#[derive(Debug, Default)]
pub struct CostChanges(HashMap<CostTarget, Vec<CostChange>>);

impl CostChanges {
    /// Reads the changes of the goods of `products`, one query per product, except the ones
    /// `besides` made. The products must be locked first.
    pub async fn read(
        ctx: &mut PostingContext,
        products: &[Uuid],
        besides: Option<Uuid>,
    ) -> Result<Self, ApiError> {
        let mut changes = CostChanges::default();
        for product_id in products {
            for row in ctx.tx.cost_changes(*product_id).await? {
                if Some(row.operation_id) != besides {
                    changes.0.entry(row.target).or_default().push(row);
                }
            }
        }
        Ok(changes)
    }

    fn of(&self, target: CostTarget) -> &[CostChange] {
        self.0.get(&target).map_or(&[], Vec::as_slice)
    }

    /// Checks that the cost of `target`, goods of `product` (the unit `serial`, if it is one), did
    /// not change after `date`:
    /// `409 insufficient_stock_at_date` otherwise, as anything done with them at today's cost
    /// would give a wrong value to the days in between.
    pub fn check(
        &self,
        target: CostTarget,
        product: &str,
        serial: Option<&str>,
        date: NaiveDate,
    ) -> Result<(), ApiError> {
        let Some(last) = last_change(self.of(target)).filter(|last| *last > date) else {
            return Ok(());
        };
        let product = product.to_owned();
        Err(match serial {
            Some(serial) => ApiError::SerialCostChangedLater {
                product,
                serial: serial.to_owned(),
                date,
                changed_on: last,
            },
            None => ApiError::InsufficientStockAtDate {
                product,
                date,
                available: Quantity::ZERO,
                cost_changed_on: Some(last),
            },
        })
    }

    /// Whether an operation recorded after `operation_id` that changed the cost of `target` is
    /// still active.
    pub fn changed_since(&self, target: CostTarget, operation_id: Uuid) -> bool {
        self.of(target)
            .iter()
            .any(|row| row.back_on.is_none() && row.operation_id > operation_id)
    }

    /// The lowest cost `target` had on any day from `date` on, when it costs `now` today and no
    /// goods moved after `date`.
    pub fn lowest_cost(
        &self,
        target: CostTarget,
        date: NaiveDate,
        now: i64,
    ) -> Result<i64, ApiError> {
        let rows = self.of(target);
        let days = rows
            .iter()
            .flat_map(|row| [Some(row.changed_on), row.back_on])
            .flatten()
            .filter(|day| *day > date)
            .chain([date]);
        let mut lowest = now;
        for day in days {
            let undone = rows.iter().map(|row| match row.back_on {
                None if row.changed_on > day => row.amount,
                Some(back_on) if row.changed_on <= day && day < back_on => -row.amount,
                _ => 0,
            });
            lowest = lowest.min(checked_sum([now].into_iter().chain(undone))?);
        }
        Ok(lowest)
    }
}

/// The latest day on which one of `rows` changed a cost: its own date, or its cancellation's.
fn last_change(rows: &[CostChange]) -> Option<NaiveDate> {
    rows.iter()
        .map(|row| row.back_on.unwrap_or(row.changed_on))
        .max()
}

/// `409 insufficient_stock_at_date` for goods of `product` that are there but cannot be used on
/// `date`, as they moved later.
pub fn none_at_date(product: &str, date: NaiveDate) -> ApiError {
    ApiError::InsufficientStockAtDate {
        product: product.to_owned(),
        date,
        available: Quantity::ZERO,
        cost_changed_on: None,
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
/// A layer whose cost was discounted or corrected may give nothing at all, so that no day shows it
/// with a negative value or with value and no goods (see [`Reserved::free`]).
#[derive(Debug, Default)]
pub struct Reserved {
    binding: HashMap<Uuid, (Quantity, i64)>,
    /// The layers whose cost on the binding day is not the cost of every day as low in quantity,
    /// or is above the cost of some other day.
    uneven: HashSet<Uuid>,
    /// The layers whose cost changed, and the last day it did when that is after the operation.
    changed: HashMap<Uuid, Option<NaiveDate>>,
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
        for (target, rows) in changes.0 {
            if let CostTarget::Layer(id) = target {
                let later = last_change(&rows).filter(|last| *last > date);
                reserved.changed.insert(id, later);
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
            let mut stands = Vec::with_capacity(days.len());
            for (quantity, cost) in days.into_values() {
                now = (now.0.checked_add(quantity)?, checked_sum([now.1, cost])?);
                stands.push(now);
                if now.0 < Quantity::ZERO {
                    lowest = lowest.min(now);
                }
            }
            if lowest.0 < Quantity::ZERO {
                let binding = (Quantity::ZERO.checked_sub(lowest.0)?, -lowest.1);
                reserved.binding.insert(layer_id, binding);
            }
            let (quantity, cost) = lowest;
            if stands
                .iter()
                .any(|day| day.1 < cost || (day.0 == quantity && day.1 != cost))
            {
                reserved.uneven.insert(layer_id);
            }
        }
        Ok(reserved)
    }

    /// The part of `layer` an operation may take: what it had on its binding day.
    ///
    /// The cost stays within `0..=cost_remaining`. Costs are rounded to the cent when goods leave,
    /// so the formula can miss that range by a cent.
    ///
    /// A layer whose cost was changed by a purchase discount or a cost correction gives nothing in
    /// three cases; its goods are never given at another cost instead:
    ///
    /// - Its cost changed after the operation's date, up or down: with a discount, a correction,
    ///   or the cancellation of one. At today's cost its goods would take out more than they were
    ///   worth then, or leave value behind without goods. Example: 10 pieces bought for 1000 in
    ///   January and a discount of 700 on March 10. An exit of the 10 dated in February would cost
    ///   300 and leave 0 pieces worth 700 until March 9.
    /// - Its binding day does not tell the cost of the other days. Goods that left before a
    ///   correction come back at their old cost, so a day with more goods can be worth less, and
    ///   two days with the same goods can be worth different amounts.
    /// - The formula gives a cost out of range. Only books kept before version 0.3 can have such a
    ///   layer: a discount could then be dated before goods that came back later.
    ///
    /// Otherwise, from the operation's date on, its cost changes only with the goods that leave
    /// and come back, and every day is worth at least the binding day. An exit takes at most that,
    /// so no day ends below zero, and a day left without goods ends without value.
    pub fn free(&self, layer: &InventoryLayer) -> Result<Layer, ApiError> {
        let (quantity, cost) = self
            .binding
            .get(&layer.id)
            .copied()
            .unwrap_or((Quantity::ZERO, 0));
        let cost = checked_sum([layer.cost_remaining, -cost])?;
        let withheld = self.changed.get(&layer.id).is_some_and(|later| {
            later.is_some()
                || self.uneven.contains(&layer.id)
                || !(0..=layer.cost_remaining).contains(&cost)
        });
        if withheld {
            return Ok(Layer {
                id: layer.id,
                qty_remaining: Quantity::ZERO,
                cost_remaining: 0,
            });
        }
        Ok(Layer {
            id: layer.id,
            qty_remaining: layer
                .qty_remaining
                .checked_sub(quantity)?
                .max(Quantity::ZERO),
            cost_remaining: cost.clamp(0, layer.cost_remaining),
        })
    }

    /// The last day the cost of one of `layers` changed, when that is after the operation's date:
    /// the reason such a layer gives nothing.
    pub fn cost_changed_on<'a>(
        &self,
        layers: impl IntoIterator<Item = &'a InventoryLayer>,
    ) -> Option<NaiveDate> {
        layers
            .into_iter()
            .filter_map(|layer| self.changed.get(&layer.id).copied().flatten())
            .max()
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
    /// What changed the cost of those units.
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
                self.unit_costs
                    .check(target, &product.name, Some(serial), self.date)?;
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
                        cost_changed_on: self.reserved.cost_changed_on(layers.iter()),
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
    fn a_layer_whose_cost_changed_is_refused_instead_of_repriced() {
        let taken = |rows: &[LaterConsumption], later| {
            let mut reserved = Reserved::compute(rows, day(6)).unwrap();
            reserved.changed.insert(Uuid::from_u128(1), later);
            let free = reserved.free(&layer(1, 10_000, 1000)).unwrap();
            (free.qty_remaining.milli(), free.cost_remaining)
        };
        let away = |cost| [used(5, Some(20), 4000, cost)];
        assert_eq!(taken(&[], Some(day(7))), (0, 0), "it changed later");
        assert_eq!(taken(&[], None), (10_000, 1000));
        assert_eq!(taken(&away(400), None), (6000, 600));
        assert_eq!(taken(&away(1200), None), (0, 0), "books of version 0.2");
        let uneven = [used(5, Some(20), 4000, 400), used(20, Some(25), 4000, 300)];
        assert_eq!(taken(&uneven, None), (0, 0));
    }

    #[test]
    fn the_cost_of_the_binding_day_stays_within_what_remains() {
        assert_eq!(free(&[used(5, Some(20), 4000, 1200)], 6), (6000, 0));
        let dear = [used(5, Some(20), 4000, 100), used(25, None, 3000, 900)];
        assert_eq!(free(&dear, 6), (9000, 1000));
    }
}
