//! Sale and purchase discounts (spec §7.7): credit notes without goods, their own operations
//! against a sale or a purchase. A discount takes money off some of the document's lines and
//! reduces the document's open item, refunding whatever exceeds what is still owed
//! ([`plan_reduction`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{AccountRef, EntryBuilder, Money, SystemAccount, split_paid};
use gridflow_store::{
    CostAdjustment, CostTarget as StockTarget, InventoryLayer, MoneyAccount, OperationLine,
    OperationStatus, Product, SerialItem, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{check_memo_and_lines, invalid};
use crate::ops::returns::{Side, Taken, taken_by_line};
use crate::ops::settlement::{plan_reduction, write_settlement};
use crate::ops::stock::{CostChanges, moves_stock};
use crate::ops::{Actor, Posted, PostingContext, checked_sum, referenced};

/// A discount (credit note) on a sale or a purchase, with no goods moving.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscountRequest {
    /// After the last closed period, not before the opening balance and not before the date of
    /// the discounted document, which itself may be in a closed period.
    pub date: NaiveDate,
    /// An active sale (`/sale-discounts`) or purchase (`/purchase-discounts`).
    pub operation_id: Uuid,
    /// The money account the refund is paid from (sale) or goes into (purchase), when the
    /// discount is worth more than the document still owes. Active and in the document's
    /// currency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_account_id: Option<Uuid>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 200 lines, each naming a different line of the document.
    pub lines: Vec<DiscountLine>,
}

/// How much is taken off one document line.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscountLine {
    /// The `line_no` of the sale's or purchase's line.
    pub source_line_no: i32,
    /// The discount before tax, in minor units of the document currency: positive, and with the
    /// subtotals of the line's earlier active discounts and returns at most the line's subtotal.
    #[schema(example = 10_000)]
    pub subtotal: i64,
}

/// Records a sale discount: validate → begin → lock the sale and its receivable → compute →
/// record → the reduction and any refund → commit.
pub async fn sale_discount(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: DiscountRequest,
) -> Result<Posted, ApiError> {
    record_discount(store, actor, Side::Customer, request).await
}

/// Records a purchase discount: validate → begin → lock the purchase, its products, the serial
/// items of its discounted lines and its payable → compute → record → lowered layers or serial
/// items, the reduction and any refund → commit.
pub async fn purchase_discount(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: DiscountRequest,
) -> Result<Posted, ApiError> {
    record_discount(store, actor, Side::Supplier, request).await
}

/// Where a purchase discount's base subtotal goes.
enum CostTarget {
    /// The whole layer of the line, by purchase line number: Inventory.
    Layer(i32),
    /// Each serial item of the line, with its new cost and the part of the discount it takes:
    /// Inventory.
    Serials(Vec<(Uuid, i64, i64)>),
    /// Some of the goods were sold or returned by the discount's date or later, or they are
    /// services: Cost of sales.
    CostOfSales,
}

async fn record_discount(
    store: &Arc<dyn Store>,
    actor: Actor,
    side: Side,
    request: DiscountRequest,
) -> Result<Posted, ApiError> {
    let memo = check_memo_and_lines("discount", request.memo.as_deref(), request.lines.len())?;
    let mut seen_lines = HashSet::with_capacity(request.lines.len());
    for line in &request.lines {
        if line.subtotal <= 0 {
            return invalid("each line's subtotal must be positive");
        }
        if !seen_lines.insert(line.source_line_no) {
            return invalid("each source line may be discounted once per request");
        }
    }

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(request.date)?;
    let source = referenced(
        ctx.tx.lock_operation(request.operation_id).await,
        "operation_id",
    )?;
    if source.kind != side.source_kind() {
        return invalid(&format!("operation_id must be a {}", side.document()));
    }
    if source.status != OperationStatus::Active {
        return Err(ApiError::Conflict("already_cancelled"));
    }
    if request.date < source.date {
        return Err(side.before_source());
    }
    let source_lines = ctx.tx.operation_lines(source.id).await?;
    let returned = taken_by_line(
        &ctx.tx
            .lines_sourced_from(source.id, side.return_kind())
            .await?,
    )?;
    let discounted = taken_by_line(
        &ctx.tx
            .lines_sourced_from(source.id, side.discount_kind())
            .await?,
    )?;

    let mut matched: Vec<(&OperationLine, i64, Taken, Taken)> =
        Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        let Some(src) = source_lines
            .iter()
            .find(|candidate| candidate.line_no == line.source_line_no)
        else {
            return invalid(&format!(
                "source_line_no must be a line of the {}",
                side.document()
            ));
        };
        let returned = returned.get(&src.line_no).copied().unwrap_or_default();
        let discounted = discounted.get(&src.line_no).copied().unwrap_or_default();
        if checked_sum([line.subtotal, returned.subtotal, discounted.subtotal])? > src.subtotal {
            return invalid(&format!(
                "the discount exceeds what earlier discounts and returns left of the {} line's subtotal",
                side.document()
            ));
        }
        matched.push((src, line.subtotal, returned, discounted));
    }

    let mut products: HashMap<Uuid, Product> = HashMap::new();
    let mut units: HashMap<i32, Vec<SerialItem>> = HashMap::new();
    if side == Side::Supplier {
        let ids: Vec<Uuid> = matched
            .iter()
            .filter_map(|(src, ..)| src.product_id)
            .collect();
        products = ctx
            .tx
            .lock_products(&ids)
            .await?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
        let serial_lines: HashSet<i32> = matched
            .iter()
            .filter(|(src, ..)| {
                src.product_id
                    .and_then(|id| products.get(&id))
                    .is_some_and(|product| product.serial_tracked)
            })
            .map(|(src, ..)| src.line_no)
            .collect();
        let mut line_of: HashMap<Uuid, i32> = HashMap::new();
        if !serial_lines.is_empty() {
            for movement in ctx.tx.serial_movements_for_operation(source.id).await? {
                if movement.direction == side.source_direction()
                    && serial_lines.contains(&movement.line_no)
                {
                    line_of.insert(movement.serial_item_id, movement.line_no);
                }
            }
        }
        let item_ids: Vec<Uuid> = line_of.keys().copied().collect();
        for item in ctx.tx.lock_serial_items(&item_ids).await? {
            if let Some(&line_no) = line_of.get(&item.id) {
                units.entry(line_no).or_default().push(item);
            }
        }
    }

    let items = ctx.tx.open_items_for_operation(source.id).await?;
    let item_ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    let mut items = ctx.tx.lock_open_items(&item_ids).await?;
    let item = match items.len() {
        1 => items.remove(0),
        _ => {
            return Err(ApiError::Backend(format!(
                "a {} without exactly one open item",
                side.document()
            )));
        }
    };
    if item.kind != side.item_kind() {
        return Err(ApiError::Backend("the open item has the wrong kind".into()));
    }
    let refund_account: Option<MoneyAccount> = match request.refund_account_id {
        Some(id) => Some(referenced(
            ctx.tx.money_account(id).await,
            "refund_account_id",
        )?),
        None => None,
    };
    let mut layers: HashMap<i32, InventoryLayer> = HashMap::new();
    if side == Side::Supplier {
        for layer in ctx.tx.layers_for_operation(source.id).await? {
            layers.insert(layer.line_no, layer);
        }
    }

    let history = match side {
        Side::Customer => History::default(),
        Side::Supplier => History::read(&mut ctx, request.date, &products, &layers, &units).await?,
    };

    let mut op = ctx.new_operation(
        side.discount_kind(),
        request.date,
        source.contact_id,
        source.currency,
        source.rate,
        memo.clone(),
    );
    op.related_id = Some(source.id);
    let mut entry = EntryBuilder::new(request.date, memo);
    let mut op_lines = Vec::with_capacity(matched.len());
    let mut repriced: Vec<i32> = Vec::new();
    let mut layer_amounts: Vec<(i32, i64)> = Vec::new();
    let mut serial_costs: Vec<(Uuid, i64, i64)> = Vec::new();
    for (line_no, (src, subtotal, returned, discounted)) in matched.iter().enumerate() {
        let line_no = i32::try_from(line_no).expect("at most 200 lines");
        let computed = ctx.money_line(
            Money::new(*subtotal, source.currency),
            src.treatment,
            source.rate,
        )?;
        let finishing =
            checked_sum([*subtotal, returned.subtotal, discounted.subtotal])? == src.subtotal;
        let left = |total: i64, returned: i64, discounted: i64| {
            total
                .checked_sub(returned)
                .and_then(|left| left.checked_sub(discounted))
                .ok_or(gridflow_core::CoreError::Overflow)
        };
        // The discount that uses up the line's subtotal takes exactly what is left of its tax
        // and base values; any other never takes more than what is left.
        let take = |computed: i64, left: i64| {
            if finishing { left } else { computed.min(left) }
        };
        let tax = take(computed.tax, left(src.tax, returned.tax, discounted.tax)?);
        let subtotal_base = take(
            computed.subtotal_base,
            left(
                src.subtotal_base,
                returned.subtotal_base,
                discounted.subtotal_base,
            )?,
        );
        let tax_base = take(
            computed.tax_base,
            left(src.tax_base, returned.tax_base, discounted.tax_base)?,
        );
        let total = checked_sum([*subtotal, tax])?;
        match side {
            Side::Customer => {
                entry.add(
                    AccountRef::System(SystemAccount::Revenue),
                    src.category_id,
                    subtotal_base,
                );
            }
            Side::Supplier => {
                let product = src.product_id.and_then(|id| products.get(&id));
                let target = cost_target(
                    product,
                    layers.get(&src.line_no),
                    units.get(&src.line_no).map(Vec::as_slice),
                    &history,
                    subtotal_base,
                )?;
                let account = match target {
                    CostTarget::Layer(source_line) => {
                        let layer = layers
                            .get_mut(&source_line)
                            .ok_or_else(|| ApiError::Backend("a layer went missing".into()))?;
                        layer.cost_in -= subtotal_base;
                        layer.cost_remaining -= subtotal_base;
                        repriced.push(source_line);
                        layer_amounts.push((source_line, subtotal_base));
                        SystemAccount::Inventory
                    }
                    CostTarget::Serials(costs) => {
                        serial_costs.extend(costs);
                        SystemAccount::Inventory
                    }
                    CostTarget::CostOfSales => SystemAccount::CostOfSales,
                };
                entry.add(AccountRef::System(account), None, -subtotal_base);
            }
        }
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no,
            product_id: src.product_id,
            category_id: src.category_id,
            fixed_asset_id: None,
            description: src.description.clone(),
            quantity: None,
            unit_price: None,
            subtotal: *subtotal,
            treatment: src.treatment,
            tax,
            total,
            subtotal_base,
            tax_base,
            cost_base: 0,
            source: Some((source.id, src.line_no)),
            adjustment_kind: None,
            production_role: None,
        });
    }
    let amount_doc = checked_sum(op_lines.iter().map(|line| line.total))?;
    let vat_base = checked_sum(op_lines.iter().map(|line| line.tax_base))?;
    let amount_base = checked_sum([
        checked_sum(op_lines.iter().map(|line| line.subtotal_base))?,
        vat_base,
    ])?;
    let pending = plan_reduction(
        &mut entry,
        &item,
        amount_doc,
        amount_base,
        vat_base,
        refund_account
            .as_ref()
            .map(|account| (account, source.rate)),
    )?;

    ctx.record(&mut op, &op_lines, entry).await?;
    let mut repriced: Vec<&InventoryLayer> = repriced
        .iter()
        .filter_map(|line_no| layers.get(line_no))
        .collect();
    repriced.sort_by_key(|layer| layer.id);
    for layer in repriced {
        ctx.tx
            .reprice_layer(layer.id, layer.cost_in, layer.cost_remaining)
            .await?;
    }
    serial_costs.sort_by_key(|(id, ..)| *id);
    for (id, cost, _) in &serial_costs {
        ctx.tx
            .set_serial_status(*id, SerialStatus::InStock, Some(*cost))
            .await?;
    }
    let mut adjustments: Vec<CostAdjustment> = Vec::new();
    for (line_no, amount) in layer_amounts {
        if let Some(layer) = layers.get(&line_no)
            && amount > 0
        {
            adjustments.push(CostAdjustment {
                operation_id: op.id,
                target: StockTarget::Layer(layer.id),
                amount,
            });
        }
    }
    for (id, _, part) in serial_costs {
        if part > 0 {
            adjustments.push(CostAdjustment {
                operation_id: op.id,
                target: StockTarget::SerialItem(id),
                amount: part,
            });
        }
    }
    if !adjustments.is_empty() {
        ctx.tx.insert_cost_adjustments(&adjustments).await?;
    }
    write_settlement(&mut ctx, op.id, pending).await?;
    ctx.finish(op.id).await
}

/// What happened after a purchase discount's own date to the goods it is about.
#[derive(Default)]
struct History {
    /// The lowest cost, on any day from it on, of the layers and units that did not move after it.
    lowest: HashMap<StockTarget, i64>,
}

impl History {
    /// Reads it for a discount dated `date`. The products must be locked first.
    async fn read(
        ctx: &mut PostingContext,
        date: NaiveDate,
        products: &HashMap<Uuid, Product>,
        layers: &HashMap<i32, InventoryLayer>,
        units: &HashMap<i32, Vec<SerialItem>>,
    ) -> Result<History, ApiError> {
        let mut still = Vec::new();
        for layer in layers.values() {
            if products.contains_key(&layer.product_id)
                && ctx.tx.layer_last_moved(layer.id).await? <= Some(date)
            {
                still.push((StockTarget::Layer(layer.id), layer.cost_remaining));
            }
        }
        let units: Vec<&SerialItem> = units.values().flatten().collect();
        let ids: Vec<Uuid> = units.iter().map(|unit| unit.id).collect();
        let arrivals = ctx.tx.serial_stock_dates(&ids).await?;
        for unit in units {
            if arrivals.get(&unit.id) <= Some(&date) {
                still.push((StockTarget::SerialItem(unit.id), unit.cost));
            }
        }
        let products: Vec<Uuid> = products.keys().copied().collect();
        let changes = CostChanges::read(ctx, &products, None).await?;
        let mut lowest = HashMap::with_capacity(still.len());
        for (target, now) in still {
            lowest.insert(target, changes.lowest_cost(target, date, now)?);
        }
        Ok(History { lowest })
    }

    /// Whether `target` did not move and was worth at least `amount` on every day.
    fn covers(&self, target: StockTarget, amount: i64) -> bool {
        self.lowest
            .get(&target)
            .is_some_and(|lowest| *lowest >= amount)
    }
}

/// Where a purchase discount worth `amount` (base currency) on one line goes (§7.7): goods that
/// were all in stock from its date until now carry it, so their cost goes down; otherwise it goes
/// to Cost of sales, whole, as for a line already used in part.
///
/// A layer is used when it is active and untouched (`qty_remaining == qty_in`). Serial items are
/// used when the line has some and all are `in_stock` with a positive cost; each takes its
/// [`split_paid`] share, by ascending id, in proportion to its cost. Either way `history` must
/// cover it: goods that were away on some day after the discount's date, or that cost less then
/// than the discount takes off (another discount, cancelled since, was in force), would end that
/// day with a negative value.
fn cost_target(
    product: Option<&Product>,
    layer: Option<&InventoryLayer>,
    units: Option<&[SerialItem]>,
    history: &History,
    amount: i64,
) -> Result<CostTarget, ApiError> {
    let Some(product) = product.filter(|product| moves_stock(product)) else {
        return Ok(CostTarget::CostOfSales);
    };
    if product.serial_tracked {
        let Some(units) = units.filter(|units| !units.is_empty()) else {
            return Ok(CostTarget::CostOfSales);
        };
        if units
            .iter()
            .any(|unit| unit.status != SerialStatus::InStock || unit.cost <= 0)
        {
            return Ok(CostTarget::CostOfSales);
        }
        let mut units: Vec<&SerialItem> = units.iter().collect();
        units.sort_by_key(|unit| unit.id);
        let costs: Vec<i64> = units.iter().map(|unit| unit.cost).collect();
        if checked_sum(costs.iter().copied())? < amount {
            return Ok(CostTarget::CostOfSales);
        }
        let parts = split_paid(amount, &costs)?;
        if units
            .iter()
            .zip(&parts)
            .any(|(unit, part)| !history.covers(StockTarget::SerialItem(unit.id), *part))
        {
            return Ok(CostTarget::CostOfSales);
        }
        return Ok(CostTarget::Serials(
            units
                .iter()
                .zip(parts)
                .map(|(unit, part)| (unit.id, unit.cost - part, part))
                .collect(),
        ));
    }
    match layer {
        Some(layer)
            if layer.active
                && layer.qty_remaining == layer.qty_in
                && layer.cost_in >= amount
                && history.covers(StockTarget::Layer(layer.id), amount) =>
        {
            Ok(CostTarget::Layer(layer.line_no))
        }
        _ => Ok(CostTarget::CostOfSales),
    }
}
