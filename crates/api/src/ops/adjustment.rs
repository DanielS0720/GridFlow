//! Inventory adjustments: shrinkage, and physical-count shortages and surpluses (spec §7.7).
//!
//! An adjustment has no contact, currency, tax or open item: it is in the base currency and its
//! entry only moves value between Inventory and the account that explains the difference.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{AccountRef, EntryBuilder, Quantity, SystemAccount, TaxTreatment};
use gridflow_store::{OperationDetail, OperationKind, OperationLine, Product, SerialStatus, Store};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{
    check_active, check_memo_and_lines, check_serials, distinct_serials, invalid,
};
use crate::ops::stock::{StockOut, add_stock, check_free, moves_stock, read_units};
use crate::ops::{Actor, PostingContext, checked_sum, referenced};

/// Why stock changes. The request-side mirror of [`gridflow_store::AdjustmentKind`], which the
/// lines record; this one only adds the OpenAPI schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentKind {
    /// Goods lost, damaged or spoiled: posted to Shrinkage. Only takes stock out.
    Shrinkage,
    /// A physical count that differs from the system: a shortage goes to Other expenses, a
    /// surplus to Other income.
    Count,
}

/// Which way the stock moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentDirection {
    /// Stock leaves: a shortage or shrinkage.
    Out,
    /// Stock arrives: a count surplus.
    In,
}

/// An adjustment of the stock on hand.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 200 lines.
    pub lines: Vec<AdjustmentLine>,
}

/// One product's stock going out or coming in.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentLine {
    /// An active product that is not a service.
    pub product_id: Uuid,
    /// `shrinkage` only goes `out`; `count` goes either way.
    pub kind: AdjustmentKind,
    pub direction: AdjustmentDirection,
    /// A positive decimal string with up to 3 decimals; whole for serial-tracked products.
    #[schema(value_type = String, example = "2")]
    pub quantity: Quantity,
    /// What the units that come in are worth in all, in minor units of the base currency; not
    /// negative. Required when `direction` is `in`, refused when it is `out` (the cost of goods
    /// that leave is the cost of the layers or units they are taken from).
    #[schema(example = 4500)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_base: Option<i64>,
    /// For a serial-tracked product, exactly `quantity` distinct serial numbers (trimmed, 1 to
    /// 64 characters): of units in stock when going `out`, new ones when coming `in`. Refused for
    /// other products.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serials: Option<Vec<String>>,
}

/// What a line does to the stock, with the value of what comes in.
#[derive(Debug, Clone, Copy)]
enum Change {
    Shrinkage,
    CountShortage,
    CountSurplus { value_base: i64 },
}

impl Change {
    /// The kind the line records.
    fn kind(self) -> gridflow_store::AdjustmentKind {
        match self {
            Change::Shrinkage => gridflow_store::AdjustmentKind::Shrinkage,
            Change::CountShortage | Change::CountSurplus { .. } => {
                gridflow_store::AdjustmentKind::Count
            }
        }
    }
}

/// A request line after the checks that need no stored data: serial numbers trimmed.
struct CheckedLine {
    product_id: Uuid,
    quantity: Quantity,
    change: Change,
    serials: Vec<String>,
}

/// Checks what an adjustment can be checked on without the store: the memo, 1 to 200 lines,
/// positive quantities, which kinds go which way, the value of what comes in, and serial numbers
/// that are valid and, for one product, distinct across all lines. Returns the trimmed memo and
/// the lines.
fn check_request(request: &AdjustmentRequest) -> Result<(String, Vec<CheckedLine>), ApiError> {
    let memo = check_memo_and_lines(
        "inventory adjustment",
        request.memo.as_deref(),
        request.lines.len(),
    )?;
    let mut seen = HashSet::new();
    let mut lines = Vec::with_capacity(request.lines.len());
    for (index, line) in request.lines.iter().enumerate() {
        if !line.quantity.is_positive() {
            return invalid("each line's quantity must be positive");
        }
        let change = match (line.kind, line.direction, line.value_base) {
            (AdjustmentKind::Shrinkage, AdjustmentDirection::In, _) => {
                return invalid("shrinkage can only take stock out");
            }
            (_, AdjustmentDirection::Out, Some(_)) => {
                return invalid("value_base is only for lines that bring stock in");
            }
            (AdjustmentKind::Count, AdjustmentDirection::In, None) => {
                return invalid("value_base is required for lines that bring stock in");
            }
            (AdjustmentKind::Count, AdjustmentDirection::In, Some(value_base)) => {
                if value_base < 0 {
                    return invalid("value_base must not be negative");
                }
                Change::CountSurplus { value_base }
            }
            (AdjustmentKind::Shrinkage, AdjustmentDirection::Out, None) => Change::Shrinkage,
            (AdjustmentKind::Count, AdjustmentDirection::Out, None) => Change::CountShortage,
        };
        lines.push(CheckedLine {
            product_id: line.product_id,
            quantity: line.quantity,
            change,
            serials: distinct_serials(&mut seen, line.product_id, line.serials.as_deref())
                .map_err(|error| error.at_line(index))?,
        });
    }
    Ok((memo, lines))
}

fn check_product(index: usize, product: &Product, line: &CheckedLine) -> Result<(), ApiError> {
    check_active(product)?;
    if !moves_stock(product) {
        return invalid("services have no stock to adjust");
    }
    check_serials(product, line.quantity, &line.serials).map_err(|error| error.at_line(index))
}

/// Records an inventory adjustment: validate → begin → lock products, read serial items and
/// layers → compute → record → layers, consumptions, serial items and movements → commit.
///
/// Lines that take stock out cost what they take, FIFO or by serial number as in a sale, in
/// order: several lines of one product take from what the earlier lines left. Shrinkage debits
/// Shrinkage and a count shortage debits Other expenses, against Inventory. A count surplus
/// debits Inventory against Other income for its `value_base` and adds a layer, or serial units,
/// worth exactly that. An adjustment that would post nothing, because every line is worth zero,
/// is a `422`: an entry needs at least two lines.
pub async fn adjust(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: AdjustmentRequest,
) -> Result<OperationDetail, ApiError> {
    let (memo, lines) = check_request(&request)?;

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(request.date)?;
    let ids: Vec<Uuid> = lines.iter().map(|line| line.product_id).collect();
    let products: HashMap<Uuid, Product> =
        referenced(ctx.tx.lock_products(&ids).await, "product_id")?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
    let mut serials_by_product: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
    for (index, line) in lines.iter().enumerate() {
        check_product(index, &products[&line.product_id], line)?;
        serials_by_product
            .entry(line.product_id)
            .or_default()
            .extend(line.serials.iter().cloned());
    }
    let units = read_units(&mut ctx, &serials_by_product).await?;
    let mut taking: Vec<Uuid> = Vec::new();
    for line in &lines {
        if !matches!(line.change, Change::CountSurplus { .. }) {
            taking.push(line.product_id);
        }
    }
    let mut out = StockOut::read(&mut ctx, &products, taking, &units, request.date).await?;

    let mut op = ctx.new_operation(
        OperationKind::InventoryAdjustment,
        request.date,
        None,
        ctx.base(),
        None,
        memo.clone(),
    );
    let mut entry = EntryBuilder::new(request.date, memo);
    let mut op_lines = Vec::with_capacity(lines.len());
    let mut moved = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let product = &products[&line.product_id];
        let line_no = i32::try_from(index).expect("at most 200 lines");
        let (value, cost) = match line.change {
            Change::Shrinkage | Change::CountShortage => {
                let cost = out
                    .take(
                        &units,
                        op.id,
                        line_no,
                        product,
                        line.quantity,
                        &line.serials,
                    )
                    .map_err(|error| error.at_line(index))?;
                let loss = match line.change {
                    Change::Shrinkage => SystemAccount::Shrinkage,
                    _ => SystemAccount::OtherExpenses,
                };
                entry.add(AccountRef::System(loss), None, cost).add(
                    AccountRef::System(SystemAccount::Inventory),
                    None,
                    -cost,
                );
                (0, cost)
            }
            Change::CountSurplus { value_base } => {
                check_free(&units, product.id, &line.serials)
                    .map_err(|error| error.at_line(index))?;
                entry
                    .add(
                        AccountRef::System(SystemAccount::Inventory),
                        None,
                        value_base,
                    )
                    .add(
                        AccountRef::System(SystemAccount::OtherIncome),
                        None,
                        -value_base,
                    );
                (value_base, 0)
            }
        };
        moved.push(checked_sum([value, cost])?);
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no,
            product_id: Some(product.id),
            category_id: None,
            fixed_asset_id: None,
            description: product.name.clone(),
            quantity: Some(line.quantity),
            unit_price: None,
            subtotal: value,
            treatment: TaxTreatment::Exempt,
            tax: 0,
            total: value,
            subtotal_base: value,
            tax_base: 0,
            cost_base: cost,
            source: None,
            adjustment_kind: Some(line.change.kind()),
            production_role: None,
        });
    }
    if checked_sum(moved)? == 0 {
        return invalid(
            "the adjustment has no value to post: at least one line needs a value above zero",
        );
    }

    ctx.record(&mut op, &op_lines, entry).await?;
    out.write(&mut ctx, SerialStatus::WrittenOff).await?;
    let mut movements = Vec::new();
    for (line, op_line) in lines.iter().zip(&op_lines) {
        if let Change::CountSurplus { value_base } = line.change {
            movements.extend(
                add_stock(
                    &mut ctx,
                    &op,
                    op_line.line_no,
                    line.product_id,
                    line.quantity,
                    value_base,
                    &line.serials,
                )
                .await?,
            );
        }
    }
    if !movements.is_empty() {
        ctx.tx.insert_serial_movements(&movements).await?;
    }
    ctx.commit(op.id).await
}
