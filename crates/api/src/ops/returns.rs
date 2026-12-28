//! Customer and supplier returns (spec §7.7): their own operations against a sale or a purchase,
//! never edits of it. A return reverses its share of the document's lines, moves the goods back
//! and reduces the document's open item, refunding whatever exceeds what is still owed
//! ([`plan_reduction`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{AccountRef, EntryBuilder, Quantity, SystemAccount, share};
use gridflow_store::{
    Consumption, CostTarget, Direction, InventoryLayer, MoneyAccount, OpenItemKind, Operation,
    OperationKind, OperationLine, OperationStatus, Product, SerialMovement, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{check_memo_and_lines, check_serials, distinct_serials, invalid};
use crate::ops::settlement::{plan_reduction, write_settlement};
use crate::ops::stock::{CostChanges, Reserved, Units, check_arrival, moves_stock};
use crate::ops::{Actor, Posted, PostingContext, checked_sum, referenced};
use crate::validate;

/// Goods a customer brings back from a sale.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerReturnRequest {
    /// After the last closed period, not before the opening balance and not before the date of
    /// the sale. The sale itself may be in a closed period.
    pub date: NaiveDate,
    /// An active sale.
    pub sale_id: Uuid,
    /// The money account the refund is paid from, when the return is worth more than the sale
    /// still owes. Active and in the sale's currency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_account_id: Option<Uuid>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 200 lines, each naming a different line of the sale.
    pub lines: Vec<ReturnLine>,
}

/// Goods the business sends back to a supplier from a purchase.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierReturnRequest {
    /// After the last closed period, not before the opening balance and not before the date of
    /// the purchase. The purchase itself may be in a closed period.
    pub date: NaiveDate,
    /// An active purchase.
    pub purchase_id: Uuid,
    /// The money account the supplier's refund goes into, when the return is worth more than
    /// the purchase still owes. Active and in the purchase's currency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_account_id: Option<Uuid>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 200 lines, each naming a different line of the purchase.
    pub lines: Vec<ReturnLine>,
}

/// How much of one document line comes back.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReturnLine {
    /// The `line_no` of the sale's or purchase's line.
    pub source_line_no: i32,
    /// A positive decimal string with up to 3 decimals, at most what the line holds minus what
    /// active returns already took back; whole for serial-tracked products.
    #[schema(value_type = String, example = "1")]
    pub quantity: Quantity,
    /// For a serial-tracked product, exactly `quantity` distinct serial numbers of units of that
    /// line. Refused for other products.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serials: Option<Vec<String>>,
}

/// Records a customer return: validate → begin → lock the sale, its products, the serial items
/// and its receivable → compute → record → layers or serial items back in stock, the reduction
/// and any refund → commit.
pub async fn customer_return(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: CustomerReturnRequest,
) -> Result<Posted, ApiError> {
    record_return(
        store,
        actor,
        Side::Customer,
        Header {
            date: request.date,
            source_id: request.sale_id,
            refund_account_id: request.refund_account_id,
            memo: request.memo,
        },
        request.lines,
    )
    .await
}

/// Records a supplier return, in the same steps as [`customer_return`]; the goods leave the
/// purchase line's own layer or are its serial items.
pub async fn supplier_return(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: SupplierReturnRequest,
) -> Result<Posted, ApiError> {
    record_return(
        store,
        actor,
        Side::Supplier,
        Header {
            date: request.date,
            source_id: request.purchase_id,
            refund_account_id: request.refund_account_id,
            memo: request.memo,
        },
        request.lines,
    )
    .await
}

/// Which side of the business a return or a discount is on: a customer's (against a sale) or a
/// supplier's (against a purchase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Customer,
    Supplier,
}

impl Side {
    pub(crate) fn source_kind(self) -> OperationKind {
        match self {
            Side::Customer => OperationKind::Sale,
            Side::Supplier => OperationKind::Purchase,
        }
    }

    pub(crate) fn return_kind(self) -> OperationKind {
        match self {
            Side::Customer => OperationKind::CustomerReturn,
            Side::Supplier => OperationKind::SupplierReturn,
        }
    }

    pub(crate) fn discount_kind(self) -> OperationKind {
        match self {
            Side::Customer => OperationKind::SaleDiscount,
            Side::Supplier => OperationKind::PurchaseDiscount,
        }
    }

    fn field(self) -> &'static str {
        match self {
            Side::Customer => "sale_id",
            Side::Supplier => "purchase_id",
        }
    }

    pub(crate) fn document(self) -> &'static str {
        match self {
            Side::Customer => "sale",
            Side::Supplier => "purchase",
        }
    }

    /// The refusal of an operation dated before the document it is about.
    pub(crate) fn before_source(self) -> ApiError {
        ApiError::BeforeSourceDate(match self {
            Side::Customer => "date must not be before the date of the sale",
            Side::Supplier => "date must not be before the date of the purchase",
        })
    }

    pub(crate) fn item_kind(self) -> OpenItemKind {
        match self {
            Side::Customer => OpenItemKind::Receivable,
            Side::Supplier => OpenItemKind::Payable,
        }
    }

    /// Which way the source document moved a serial-tracked unit.
    pub(crate) fn source_direction(self) -> Direction {
        match self {
            Side::Customer => Direction::Out,
            Side::Supplier => Direction::In,
        }
    }
}

struct Header {
    date: NaiveDate,
    source_id: Uuid,
    refund_account_id: Option<Uuid>,
    memo: Option<String>,
}

/// What earlier active returns (or discounts) already took from one source line.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    pub(crate) quantity: Quantity,
    pub(crate) subtotal: i64,
    pub(crate) tax: i64,
    pub(crate) subtotal_base: i64,
    pub(crate) tax_base: i64,
    pub(crate) cost_base: i64,
}

impl Default for Taken {
    fn default() -> Self {
        Taken {
            quantity: Quantity::ZERO,
            subtotal: 0,
            tax: 0,
            subtotal_base: 0,
            tax_base: 0,
            cost_base: 0,
        }
    }
}

/// Sums `lines`, the lines of active returns or discounts of one document, by source line.
pub(crate) fn taken_by_line(lines: &[OperationLine]) -> Result<HashMap<i32, Taken>, ApiError> {
    let mut taken: HashMap<i32, Taken> = HashMap::new();
    for line in lines {
        if let Some((_, line_no)) = line.source {
            taken.entry(line_no).or_default().add(line)?;
        }
    }
    Ok(taken)
}

/// A return's part of one amount of a source line: what is left of `total` after earlier
/// returns (`returned`) and discounts (`discounted`), shared over the quantity earlier returns
/// left (`whole - returned_qty`). The return that takes the last of the quantity gets exactly what
/// is left, so returns and discounts on a line always add up to the line.
fn remaining_share(
    total: i64,
    returned: i64,
    discounted: i64,
    whole: Quantity,
    returned_qty: Quantity,
    part: Quantity,
) -> Result<i64, ApiError> {
    let overflow = || ApiError::from(gridflow_core::CoreError::Overflow);
    let left = total
        .checked_sub(returned)
        .and_then(|left| left.checked_sub(discounted))
        .ok_or_else(overflow)?;
    let left_qty = whole.checked_sub(returned_qty)?;
    if part == left_qty {
        return Ok(left);
    }
    Ok(share(left, part, left_qty)?)
}

impl Taken {
    fn add(&mut self, line: &OperationLine) -> Result<(), ApiError> {
        let overflow = || ApiError::from(gridflow_core::CoreError::Overflow);
        self.quantity = self
            .quantity
            .checked_add(line.quantity.unwrap_or(Quantity::ZERO))?;
        self.subtotal = self
            .subtotal
            .checked_add(line.subtotal)
            .ok_or_else(overflow)?;
        self.tax = self.tax.checked_add(line.tax).ok_or_else(overflow)?;
        self.subtotal_base = self
            .subtotal_base
            .checked_add(line.subtotal_base)
            .ok_or_else(overflow)?;
        self.tax_base = self
            .tax_base
            .checked_add(line.tax_base)
            .ok_or_else(overflow)?;
        self.cost_base = self
            .cost_base
            .checked_add(line.cost_base)
            .ok_or_else(overflow)?;
        Ok(())
    }
}

/// One request line matched with the source line it returns from.
struct Matched {
    source: OperationLine,
    product_id: Uuid,
    quantity: Quantity,
    serials: Vec<String>,
    taken: Taken,
    discounted: Taken,
}

async fn record_return(
    store: &Arc<dyn Store>,
    actor: Actor,
    side: Side,
    header: Header,
    lines: Vec<ReturnLine>,
) -> Result<Posted, ApiError> {
    let memo = check_memo_and_lines("return", header.memo.as_deref(), lines.len())?;
    let mut seen_lines = HashSet::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        if !line.quantity.is_positive() {
            return invalid("each line's quantity must be positive");
        }
        if !seen_lines.insert(line.source_line_no) {
            return invalid("each source line may be returned once per request");
        }
        for serial in line.serials.iter().flatten() {
            validate::serial(serial).map_err(|error| error.at_line(index))?;
        }
    }

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(header.date)?;
    let source = referenced(ctx.tx.lock_operation(header.source_id).await, side.field())?;
    if source.kind != side.source_kind() {
        return invalid(&format!("{} must be a {}", side.field(), side.document()));
    }
    if source.status != OperationStatus::Active {
        return Err(ApiError::Conflict("already_cancelled"));
    }
    if header.date < source.date {
        return Err(side.before_source());
    }
    let source_lines = ctx.tx.operation_lines(source.id).await?;
    let previous = ctx
        .tx
        .lines_sourced_from(source.id, side.return_kind())
        .await?;
    let taken = taken_by_line(&previous)?;
    let discounts = ctx
        .tx
        .lines_sourced_from(source.id, side.discount_kind())
        .await?;
    let discounted = taken_by_line(&discounts)?;

    let mut seen_serials = HashSet::new();
    let mut matched = Vec::with_capacity(lines.len());
    for (index, line) in lines.into_iter().enumerate() {
        let Some(source_line) = source_lines
            .iter()
            .find(|candidate| candidate.line_no == line.source_line_no)
        else {
            return invalid(&format!(
                "source_line_no must be a line of the {}",
                side.document()
            ));
        };
        let (Some(product_id), Some(sold)) = (source_line.product_id, source_line.quantity) else {
            return invalid(&format!(
                "source_line_no must be a product line of the {}",
                side.document()
            ));
        };
        let taken = taken.get(&line.source_line_no).copied().unwrap_or_default();
        if taken.quantity.checked_add(line.quantity)? > sold {
            return invalid(&format!(
                "the quantity returned exceeds what the {} line holds and earlier returns left",
                side.document()
            ));
        }
        let serials = distinct_serials(&mut seen_serials, product_id, line.serials.as_deref())
            .map_err(|error| error.at_line(index))?;
        matched.push(Matched {
            source: source_line.clone(),
            product_id,
            quantity: line.quantity,
            serials,
            taken,
            discounted: discounted
                .get(&line.source_line_no)
                .copied()
                .unwrap_or_default(),
        });
    }

    let ids: Vec<Uuid> = matched.iter().map(|line| line.product_id).collect();
    let products: HashMap<Uuid, Product> = ctx
        .tx
        .lock_products(&ids)
        .await?
        .into_iter()
        .map(|product| (product.id, product))
        .collect();
    for (index, line) in matched.iter().enumerate() {
        let product = product_of(&products, line.product_id)?;
        check_serials(product, line.quantity, &line.serials)
            .map_err(|error| error.at_line(index))?;
    }
    let source_units = source_units(&mut ctx, side, &source, &previous).await?;
    let units = lock_line_units(&mut ctx, &source_units, &matched).await?;
    let (arrivals, unit_costs) = match side {
        Side::Customer => (BTreeMap::new(), CostChanges::default()),
        Side::Supplier => {
            let unit_ids: Vec<Uuid> = units
                .values()
                .flat_map(|found| found.values().map(|item| item.id))
                .collect();
            let tracked: Vec<Uuid> = units.keys().copied().collect();
            (
                ctx.tx.serial_stock_dates(&unit_ids).await?,
                CostChanges::read(&mut ctx, &tracked, None).await?,
            )
        }
    };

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
    let refund_account: Option<MoneyAccount> = match header.refund_account_id {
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
    let reserved = match side {
        Side::Customer => Reserved::default(),
        Side::Supplier => {
            let layered: BTreeSet<Uuid> = products
                .values()
                .filter(|product| moves_stock(product) && !product.serial_tracked)
                .map(|product| product.id)
                .collect();
            Reserved::read(&mut ctx, &layered, header.date).await?
        }
    };

    let mut op = ctx.new_operation(
        side.return_kind(),
        header.date,
        source.contact_id,
        source.currency,
        source.rate,
        memo.clone(),
    );
    op.related_id = Some(source.id);
    let mut entry = EntryBuilder::new(header.date, memo);
    let mut op_lines = Vec::with_capacity(matched.len());
    let mut goods = Goods::default();
    for (index, line) in matched.iter().enumerate() {
        let line_no = i32::try_from(index).expect("at most 200 lines");
        let product = product_of(&products, line.product_id)?;
        let src = &line.source;
        let whole = src.quantity.unwrap_or(Quantity::ZERO);
        let part = |total: i64, taken: i64, discounted: i64| {
            remaining_share(
                total,
                taken,
                discounted,
                whole,
                line.taken.quantity,
                line.quantity,
            )
        };
        let (taken, discounted) = (&line.taken, &line.discounted);
        let subtotal = part(src.subtotal, taken.subtotal, discounted.subtotal)?;
        let tax = part(src.tax, taken.tax, discounted.tax)?;
        let subtotal_base = part(
            src.subtotal_base,
            taken.subtotal_base,
            discounted.subtotal_base,
        )?;
        let tax_base = part(src.tax_base, taken.tax_base, discounted.tax_base)?;
        let total = checked_sum([subtotal, tax])?;
        let cost = match side {
            Side::Customer => {
                let cost = if product.serial_tracked {
                    goods
                        .serials_back(&units, &source_units, op.id, line_no, product, line)
                        .map_err(|error| error.at_line(index))?
                } else {
                    part(src.cost_base, taken.cost_base, 0)?
                };
                if moves_stock(product) && !product.serial_tracked {
                    goods
                        .layers_in
                        .push((line_no, line.product_id, line.quantity, cost));
                }
                entry
                    .add(
                        AccountRef::System(SystemAccount::Revenue),
                        src.category_id,
                        subtotal_base,
                    )
                    .add(AccountRef::System(SystemAccount::Inventory), None, cost)
                    .add(AccountRef::System(SystemAccount::CostOfSales), None, -cost);
                cost
            }
            Side::Supplier => {
                let cost = if product.serial_tracked {
                    let unit = (&units, &arrivals, &unit_costs, header.date);
                    goods
                        .serials_out(unit, &source_units, op.id, line_no, product, line)
                        .map_err(|error| error.at_line(index))?
                } else {
                    let layer = layers.get_mut(&src.line_no).ok_or_else(|| {
                        ApiError::Backend("a purchase line without its layer".into())
                    })?;
                    goods
                        .take_from_layer(
                            (layer, &reserved),
                            (product, header.date),
                            op.id,
                            line_no,
                            line.quantity,
                        )
                        .map_err(|error| error.at_line(index))?
                };
                let difference = cost
                    .checked_sub(subtotal_base)
                    .ok_or(gridflow_core::CoreError::Overflow)?;
                entry
                    .add(AccountRef::System(SystemAccount::Inventory), None, -cost)
                    .add(
                        AccountRef::System(SystemAccount::CostOfSales),
                        None,
                        difference,
                    );
                cost
            }
        };
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no,
            product_id: Some(line.product_id),
            category_id: src.category_id,
            fixed_asset_id: None,
            description: src.description.clone(),
            quantity: Some(line.quantity),
            unit_price: src.unit_price,
            subtotal,
            treatment: src.treatment,
            tax,
            total,
            subtotal_base,
            tax_base,
            cost_base: cost,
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
    if amount_doc <= 0 {
        return invalid("the return must be worth more than zero");
    }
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
    goods.write(&mut ctx, &op, side, &layers).await?;
    write_settlement(&mut ctx, op.id, pending).await?;
    ctx.finish(op.id).await
}

fn product_of(products: &HashMap<Uuid, Product>, id: Uuid) -> Result<&Product, ApiError> {
    products
        .get(&id)
        .ok_or_else(|| ApiError::Backend("lock_products skipped a product".into()))
}

/// The serial units a source document moved, by serial item id (the line and cost of the
/// movement), and those of them that earlier active returns already moved back.
struct SourceUnits {
    moved: HashMap<Uuid, (i32, i64)>,
    returned: HashSet<Uuid>,
}

async fn source_units(
    ctx: &mut PostingContext,
    side: Side,
    source: &Operation,
    previous: &[OperationLine],
) -> Result<SourceUnits, ApiError> {
    let moved: HashMap<Uuid, (i32, i64)> = ctx
        .tx
        .serial_movements_for_operation(source.id)
        .await?
        .into_iter()
        .filter(|movement| movement.direction == side.source_direction())
        .map(|movement| (movement.serial_item_id, (movement.line_no, movement.cost)))
        .collect();
    let returns: HashSet<Uuid> = previous.iter().map(|line| line.operation_id).collect();
    let mut returns: Vec<Uuid> = returns.into_iter().collect();
    returns.sort();
    let mut returned = HashSet::new();
    for id in returns {
        for movement in ctx.tx.serial_movements_for_operation(id).await? {
            returned.insert(movement.serial_item_id);
        }
    }
    Ok(SourceUnits { moved, returned })
}

/// Reads and locks the units the source document moved on the lines that name serial numbers,
/// by product and serial number. A serial number can belong to several units (one returned to
/// the supplier and a newer one bought later), so the units are taken from what the source
/// moved, never by looking the serial up in the product: the unit named is the one on the
/// returned line. The products must be locked first.
async fn lock_line_units(
    ctx: &mut PostingContext,
    source: &SourceUnits,
    matched: &[Matched],
) -> Result<Units, ApiError> {
    let lines: HashSet<i32> = matched
        .iter()
        .filter(|line| !line.serials.is_empty())
        .map(|line| line.source.line_no)
        .collect();
    let ids: Vec<Uuid> = source
        .moved
        .iter()
        .filter(|(_, (line_no, _))| lines.contains(line_no))
        .map(|(id, _)| *id)
        .collect();
    let mut units = Units::new();
    for item in ctx.tx.lock_serial_items(&ids).await? {
        units
            .entry(item.product_id)
            .or_default()
            .insert(item.serial.clone(), item);
    }
    Ok(units)
}

/// The unit named `serial` and the cost it moved at in the source document; a serial that is
/// unknown or was not moved on the returned line is a `422`.
fn line_unit<'a>(
    units: &'a Units,
    source: &SourceUnits,
    product: &Product,
    line: &Matched,
    serial: &str,
) -> Result<(&'a gridflow_store::SerialItem, i64), ApiError> {
    units
        .get(&product.id)
        .and_then(|found| found.get(serial))
        .and_then(|item| match source.moved.get(&item.id) {
            Some(&(moved_line, cost)) if moved_line == line.source.line_no => Some((item, cost)),
            _ => None,
        })
        .ok_or_else(|| {
            ApiError::Validation("each serial must be a unit of the returned line".into())
        })
}

/// The inventory side of a return, planned in memory and written once the entry is recorded.
#[derive(Default)]
struct Goods {
    /// Customer returns of goods without serial numbers: `(line_no, product, quantity, cost)`
    /// of the new layer.
    layers_in: Vec<(i32, Uuid, Quantity, i64)>,
    /// Supplier returns: the purchase layers taken from, by purchase line number.
    touched: Vec<i32>,
    consumptions: Vec<Consumption>,
    /// Serial items and the status they move to.
    units: Vec<(Uuid, SerialStatus, i64)>,
    movements: Vec<SerialMovement>,
}

impl Goods {
    /// The named units of a sale line come back in stock at the cost they left with. A serial
    /// that is unknown or was not sold on that line is a `422`; one that earlier returns already
    /// brought back, or that is not `sold`, is `409 serial_unavailable`.
    fn serials_back(
        &mut self,
        units: &Units,
        sold: &SourceUnits,
        op_id: Uuid,
        line_no: i32,
        product: &Product,
        line: &Matched,
    ) -> Result<i64, ApiError> {
        let mut costs = Vec::with_capacity(line.serials.len());
        for serial in &line.serials {
            let (item, cost) = line_unit(units, sold, product, line, serial)?;
            if sold.returned.contains(&item.id) || item.status != SerialStatus::Sold {
                return Err(ApiError::Conflict("serial_unavailable"));
            }
            costs.push(cost);
            self.units.push((item.id, SerialStatus::InStock, cost));
            self.movements.push(SerialMovement {
                serial_item_id: item.id,
                operation_id: op_id,
                line_no,
                direction: Direction::In,
                cost,
            });
        }
        checked_sum(costs)
    }

    /// The named units of a purchase line go back to the supplier at their cost. A serial that is
    /// unknown or was not bought on that line is a `422`; one that is not in stock is
    /// `409 serial_unavailable`; one that came back into stock only after the return's date
    /// (a customer returned it later, or a later cancellation brought it back) is
    /// `409 serial_unavailable_at_date`, and one whose cost changed after that date is
    /// `409 insufficient_stock_at_date`. The first argument is the units read, the dates they last
    /// came in, what changed their cost and the return's date.
    fn serials_out(
        &mut self,
        (units, arrivals, unit_costs, date): (
            &Units,
            &BTreeMap<Uuid, NaiveDate>,
            &CostChanges,
            NaiveDate,
        ),
        bought: &SourceUnits,
        op_id: Uuid,
        line_no: i32,
        product: &Product,
        line: &Matched,
    ) -> Result<i64, ApiError> {
        let mut costs = Vec::with_capacity(line.serials.len());
        for serial in &line.serials {
            let (item, _) = line_unit(units, bought, product, line, serial)?;
            if item.status != SerialStatus::InStock {
                return Err(ApiError::Conflict("serial_unavailable"));
            }
            check_arrival(arrivals, item, date)?;
            unit_costs.check(
                CostTarget::SerialItem(item.id),
                &product.name,
                Some(serial),
                date,
            )?;
            costs.push(item.cost);
            self.units
                .push((item.id, SerialStatus::Returned, item.cost));
            self.movements.push(SerialMovement {
                serial_item_id: item.id,
                operation_id: op_id,
                line_no,
                direction: Direction::Out,
                cost: item.cost,
            });
        }
        checked_sum(costs)
    }

    /// Takes `quantity` from the purchase line's own layer at its remaining unit cost; a layer
    /// with less left is `409 layer_consumed`. A layer that has enough now but had less on
    /// some day from the return's `date` on, because a later cancellation brought goods back, or
    /// whose cost changed after that date, is `409 insufficient_stock_at_date`, about `product`.
    fn take_from_layer(
        &mut self,
        (layer, reserved): (&mut InventoryLayer, &Reserved),
        (product, date): (&Product, NaiveDate),
        op_id: Uuid,
        line_no: i32,
        quantity: Quantity,
    ) -> Result<i64, ApiError> {
        if !layer.active || layer.qty_remaining < quantity {
            return Err(ApiError::Conflict("layer_consumed"));
        }
        let free = reserved.free(layer)?;
        if free.qty_remaining < quantity {
            return Err(ApiError::InsufficientStockAtDate {
                product: product.name.clone(),
                date,
                available: free.qty_remaining,
                cost_changed_on: reserved.cost_changed_on([&*layer]),
            });
        }
        let cost = share(free.cost_remaining, quantity, free.qty_remaining)?;
        layer.qty_remaining = layer.qty_remaining.checked_sub(quantity)?;
        layer.cost_remaining = layer
            .cost_remaining
            .checked_sub(cost)
            .ok_or(gridflow_core::CoreError::Overflow)?;
        self.touched.push(layer.line_no);
        self.consumptions.push(Consumption {
            operation_id: op_id,
            line_no,
            layer_id: layer.id,
            quantity,
            cost,
        });
        Ok(cost)
    }

    async fn write(
        self,
        ctx: &mut PostingContext,
        op: &Operation,
        side: Side,
        layers: &HashMap<i32, InventoryLayer>,
    ) -> Result<(), ApiError> {
        for (line_no, product_id, quantity, cost) in self.layers_in {
            ctx.tx
                .insert_layer(&InventoryLayer {
                    id: Uuid::now_v7(),
                    product_id,
                    operation_id: op.id,
                    line_no,
                    date: op.date,
                    qty_in: quantity,
                    cost_in: cost,
                    qty_remaining: quantity,
                    cost_remaining: cost,
                    active: true,
                })
                .await?;
        }
        if side == Side::Supplier {
            let mut used: Vec<&InventoryLayer> = self
                .touched
                .iter()
                .filter_map(|line_no| layers.get(line_no))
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
        }
        if !self.consumptions.is_empty() {
            ctx.tx.insert_consumptions(&self.consumptions).await?;
        }
        for (id, status, cost) in self.units {
            ctx.tx.set_serial_status(id, status, Some(cost)).await?;
        }
        if !self.movements.is_empty() {
            ctx.tx.insert_serial_movements(&self.movements).await?;
        }
        Ok(())
    }
}
