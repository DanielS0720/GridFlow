//! Correcting the cost of an opening line (owner decision D2-A): what is **left** of the goods gets
//! the cost it should have had, and the difference goes to opening balance equity, never to the
//! income statement. Sales already made keep the cost they were recorded with, and no report
//! before the correction's date changes.
//!
//! What is left costs `cost_base * qty_remaining / qty_in`, rounded half away from zero.
//! `cost_base` is always about the whole line as it was loaded, so correcting a line again
//! replaces the earlier correction instead of adding to it. Layers and units are valued in the
//! base currency, whatever money the business first paid with, so no exchange rate is involved.
//!
//! **No day before the correction may end up with a negative value**, so a correction cannot be
//! dated before the last day its goods were used, came back or changed cost, and an exit cannot be
//! dated before the cost of its goods changed ([`CostChanges`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, CoreError, EntryBuilder, Quantity, SystemAccount, TaxTreatment, share,
};
use gridflow_store::{
    CostAdjustment, CostTarget, Direction, InventoryLayer, OperationKind, OperationLine,
    OperationStatus, Product, SerialItem, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{UNIT_MILLI, invalid};
use crate::ops::opening::MAX_ENTRIES;
use crate::ops::stock::{CostChanges, check_arrival, none_at_date};
use crate::ops::{Actor, Posted, PostingContext, checked_sum};
use crate::validate;

/// The right cost of stock lines of the active opening.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CostCorrectionRequest {
    /// The day the new cost counts from: after the last closed period, not before the opening,
    /// and not before the last day the goods were used or corrected.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 5000 lines, each about a different line or serial unit of the opening. A line that
    /// already has the cost it states is left out of what is recorded.
    pub lines: Vec<CostCorrectionLine>,
}

/// The right cost of one stock line of the opening, or of one of its serial units.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CostCorrectionLine {
    /// The `line_no` of a stock line of the opening.
    #[schema(example = 0)]
    pub opening_line_no: i32,
    /// Required for a serial-tracked product, refused for others: a unit of that line.
    #[schema(example = "SN-001")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// What the whole line should have cost, also the part already used, or for a serial-tracked
    /// product what that unit should have cost. In minor units of the base currency; zero or
    /// more.
    #[schema(example = 18_000)]
    pub cost_base: i64,
}

/// A line that changes the cost of what is left.
struct Change {
    source: (Uuid, i32),
    product_id: Uuid,
    description: String,
    left: Quantity,
    /// What is left costs this from now on.
    cost: i64,
    /// How much more it costs than before.
    difference: i64,
    write: Write,
}

enum Write {
    Layer { id: Uuid, cost_in: i64 },
    Unit(Uuid),
}

impl Change {
    fn target(&self) -> CostTarget {
        match self.write {
            Write::Layer { id, .. } => CostTarget::Layer(id),
            Write::Unit(id) => CostTarget::SerialItem(id),
        }
    }
}

/// A `422` with a fixed message about line `index` of the request.
fn refuse<T>(index: usize, message: &str) -> Result<T, ApiError> {
    Err(ApiError::Validation(message.to_owned()).at_line(index))
}

/// The checks that need no stored data. Returns the trimmed memo and the trimmed serial of each
/// line.
fn check_request(
    request: &CostCorrectionRequest,
) -> Result<(String, Vec<Option<String>>), ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;
    if request.lines.is_empty() || request.lines.len() > MAX_ENTRIES {
        return invalid(&format!(
            "each cost correction needs 1 to {MAX_ENTRIES} lines"
        ));
    }
    let mut seen = HashSet::new();
    let mut serials = Vec::with_capacity(request.lines.len());
    for (index, line) in request.lines.iter().enumerate() {
        let serial = line.serial.as_deref().map(validate::serial).transpose();
        let serial = serial.map_err(|error| error.at_line(index))?;
        if line.cost_base < 0 {
            return refuse(index, "cost_base must not be negative");
        }
        if !seen.insert((line.opening_line_no, serial.clone())) {
            return refuse(index, "a line of the opening is repeated");
        }
        serials.push(serial);
    }
    Ok((memo, serials))
}

/// What the lines are checked against, read once their products are locked.
struct Opened {
    date: NaiveDate,
    layers: HashMap<i32, InventoryLayer>,
    units: HashMap<(i32, String), SerialItem>,
    arrivals: BTreeMap<Uuid, NaiveDate>,
    corrections: CostChanges,
}

impl Opened {
    /// What `line` changes of the goods of `stock`, the opening line it names: `None` when what is
    /// left already has that cost.
    async fn change(
        &self,
        ctx: &mut PostingContext,
        line: &CostCorrectionLine,
        serial: Option<&String>,
        stock: &OperationLine,
        product: &Product,
    ) -> Result<Option<Change>, ApiError> {
        let source = (stock.operation_id, stock.line_no);
        let change = if product.serial_tracked {
            let Some(serial) = serial else {
                return invalid("serial is required for a serial-tracked product");
            };
            let Some(unit) = self.units.get(&(stock.line_no, serial.clone())) else {
                return invalid("serial must be a unit of the opening line");
            };
            if unit.status != SerialStatus::InStock {
                return Err(ApiError::Conflict("layer_consumed"));
            }
            let difference = line.cost_base - unit.cost;
            if difference == 0 {
                return Ok(None);
            }
            check_arrival(&self.arrivals, unit, self.date)?;
            Change {
                source,
                product_id: product.id,
                description: format!("{} ({serial})", product.name),
                left: Quantity::from_milli(UNIT_MILLI),
                cost: line.cost_base,
                difference,
                write: Write::Unit(unit.id),
            }
        } else {
            if serial.is_some() {
                return invalid("serial is only for a serial-tracked product");
            }
            let layer = self
                .layers
                .get(&stock.line_no)
                .ok_or_else(|| ApiError::Backend("an opening line without its layer".into()))?;
            if !layer.active || !layer.qty_remaining.is_positive() {
                return Err(ApiError::Conflict("layer_consumed"));
            }
            let cost = share(line.cost_base, layer.qty_remaining, layer.qty_in)?;
            let difference = cost - layer.cost_remaining;
            if difference == 0 {
                return Ok(None);
            }
            if ctx.tx.layer_last_moved(layer.id).await? > Some(self.date) {
                return Err(none_at_date(&product.name, self.date));
            }
            Change {
                source,
                product_id: product.id,
                description: product.name.clone(),
                left: layer.qty_remaining,
                cost,
                difference,
                write: Write::Layer {
                    id: layer.id,
                    cost_in: checked_sum([layer.cost_in, difference])?,
                },
            }
        };
        self.corrections.check(
            change.target(),
            &product.name,
            serial.map(String::as_str),
            self.date,
        )?;
        Ok(Some(change))
    }
}

/// Records a cost correction: validate → begin → lock the active opening → check the date → lock
/// the products and units of the lines → compute → record → new costs and their adjustments →
/// commit.
///
/// The entry debits Inventory and credits OpeningBalanceEquity with what the costs went up, and
/// the other way round with what they went down; it touches no income-statement account. The
/// operation has the opening as `related_id`, and one line per cost that changed: its `source` is
/// the opening line, `quantity` and `cost_base` are what is left and its new cost, and the
/// amounts are the difference.
pub async fn correct_opening_cost(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: CostCorrectionRequest,
) -> Result<Posted, ApiError> {
    let (memo, serials) = check_request(&request)?;

    let mut ctx = PostingContext::begin(store, actor).await?;
    let Some(opening) = ctx.tx.active_opening().await? else {
        return Err(ApiError::Conflict("no_opening"));
    };
    // It may have been cancelled while this waited for the lock.
    let opening = ctx.tx.lock_operation(opening.id).await?;
    if opening.status != OperationStatus::Active {
        return Err(ApiError::Conflict("no_opening"));
    }
    ctx.check_date(request.date)?;

    let stock: HashMap<i32, (Uuid, OperationLine)> = ctx
        .tx
        .operation_lines(opening.id)
        .await?
        .into_iter()
        .filter_map(|line| Some((line.line_no, (line.product_id?, line))))
        .collect();
    let mut product_ids = BTreeSet::new();
    for (index, line) in request.lines.iter().enumerate() {
        let Some((product_id, _)) = stock.get(&line.opening_line_no) else {
            return refuse(index, "opening_line_no must be a stock line of the opening");
        };
        product_ids.insert(*product_id);
    }
    let ids: Vec<Uuid> = product_ids.iter().copied().collect();
    let products: HashMap<Uuid, Product> = ctx
        .tx
        .lock_products(&ids)
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect();
    let opened = read_opened(&mut ctx, opening.id, &request, &ids).await?;

    let mut changes = Vec::new();
    for (index, (line, serial)) in request.lines.iter().zip(&serials).enumerate() {
        let (product_id, stock) = &stock[&line.opening_line_no];
        let change = opened
            .change(
                &mut ctx,
                line,
                serial.as_ref(),
                stock,
                &products[product_id],
            )
            .await
            .map_err(|error| error.at_line(index))?;
        changes.extend(change);
    }
    if changes.is_empty() {
        return invalid("no line changes the cost of what is left");
    }

    let base = ctx.base();
    let mut op = ctx.new_operation(
        OperationKind::CostCorrection,
        request.date,
        None,
        base,
        None,
        memo.clone(),
    );
    op.related_id = Some(opening.id);
    let (up, down): (Vec<i64>, Vec<i64>) = changes
        .iter()
        .map(|change| change.difference)
        .partition(|difference| *difference > 0);
    let mut entry = EntryBuilder::new(request.date, memo);
    for total in [checked_sum(up)?, checked_sum(down)?] {
        let equity = total.checked_neg().ok_or(CoreError::Overflow)?;
        entry
            .add(AccountRef::System(SystemAccount::Inventory), None, total)
            .add(
                AccountRef::System(SystemAccount::OpeningBalanceEquity),
                None,
                equity,
            );
    }
    let lines: Vec<OperationLine> = changes
        .iter()
        .enumerate()
        .map(|(line_no, change)| correction_line(op.id, line_no, change))
        .collect();
    ctx.record(&mut op, &lines, entry).await?;

    changes.sort_by_key(Change::target);
    let mut adjustments = Vec::with_capacity(changes.len());
    for change in &changes {
        match change.write {
            Write::Layer { id, cost_in } => {
                ctx.tx.reprice_layer(id, cost_in, change.cost).await?;
            }
            Write::Unit(id) => {
                ctx.tx
                    .set_serial_status(id, SerialStatus::InStock, Some(change.cost))
                    .await?;
            }
        }
        adjustments.push(CostAdjustment {
            operation_id: op.id,
            target: change.target(),
            amount: -change.difference,
        });
    }
    ctx.tx.insert_cost_adjustments(&adjustments).await?;
    ctx.finish(op.id).await
}

/// Reads the goods of the opening that `request` is about, locking the serial units on the lines
/// that name one. `products` must be locked first.
async fn read_opened(
    ctx: &mut PostingContext,
    opening_id: Uuid,
    request: &CostCorrectionRequest,
    products: &[Uuid],
) -> Result<Opened, ApiError> {
    let layers = ctx
        .tx
        .layers_for_operation(opening_id)
        .await?
        .into_iter()
        .map(|layer| (layer.line_no, layer))
        .collect();
    let with_serial: HashSet<i32> = request
        .lines
        .iter()
        .filter(|line| line.serial.is_some())
        .map(|line| line.opening_line_no)
        .collect();
    let mut units = HashMap::new();
    let mut arrivals = BTreeMap::new();
    if !with_serial.is_empty() {
        let lines: HashMap<Uuid, i32> = ctx
            .tx
            .serial_movements_for_operation(opening_id)
            .await?
            .into_iter()
            .filter(|row| row.direction == Direction::In && with_serial.contains(&row.line_no))
            .map(|row| (row.serial_item_id, row.line_no))
            .collect();
        let ids: Vec<Uuid> = lines.keys().copied().collect();
        for unit in ctx.tx.lock_serial_items(&ids).await? {
            units.insert((lines[&unit.id], unit.serial.clone()), unit);
        }
        arrivals = ctx.tx.serial_stock_dates(&ids).await?;
    }
    Ok(Opened {
        date: request.date,
        layers,
        units,
        arrivals,
        corrections: CostChanges::read(ctx, products, None).await?,
    })
}

fn correction_line(operation_id: Uuid, line_no: usize, change: &Change) -> OperationLine {
    OperationLine {
        operation_id,
        line_no: i32::try_from(line_no).expect("at most MAX_ENTRIES lines"),
        product_id: Some(change.product_id),
        category_id: None,
        fixed_asset_id: None,
        description: change.description.clone(),
        quantity: Some(change.left),
        unit_price: None,
        subtotal: change.difference,
        treatment: TaxTreatment::Exempt,
        tax: 0,
        total: change.difference,
        subtotal_base: change.difference,
        tax_base: 0,
        cost_base: change.cost,
        source: Some(change.source),
        adjustment_kind: None,
        production_role: None,
    }
}
