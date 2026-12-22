//! The inventory at a date and the shrinkage of a range, from one report snapshot.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use gridflow_core::{CoreError, DateRange, Quantity};
use gridflow_store::{
    AdjustmentKind, OperationKind, ProductKind, ReportLine, ReportReader, StockRow,
};
use uuid::Uuid;

use super::income::data_error;
use crate::error::ApiError;

/// `value × 1000 / on_hand_milli`: the cost of one unit in minor units of the base currency,
/// rounded half away from zero, for display only. `None` when nothing is on hand. Computed in
/// `i128` so no intermediate product overflows; a unit cost that does not fit in an `i64` is a
/// data error.
pub fn unit_cost(value: i64, on_hand: Quantity) -> Result<Option<i64>, ApiError> {
    let divisor = i128::from(on_hand.milli());
    if divisor == 0 {
        return Ok(None);
    }
    let numerator = i128::from(value) * 1_000;
    let mut quotient = numerator / divisor;
    let remainder = numerator % divisor;
    if remainder.abs() * 2 >= divisor.abs() {
        quotient += if (numerator < 0) == (divisor < 0) {
            1
        } else {
            -1
        };
    }
    i64::try_from(quotient)
        .map(Some)
        .map_err(|_| data_error("unit cost", CoreError::Overflow))
}

/// What the shrinkage lines of one product took out in a range: quantity and cost, net of
/// cancellations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShrinkageFigures {
    pub quantity: Quantity,
    pub amount: i64,
}

/// An inventory adjustment line whose kind is not recorded (written before kinds were, in an
/// adjustment that mixed shrinkage and count lines). Signed like a [`ReportLine`]: a cancelled
/// line shows again with the opposite sign on the cancellation's date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclassifiedLine {
    pub date: NaiveDate,
    pub operation_id: Uuid,
    pub product_id: Option<Uuid>,
    pub quantity: Quantity,
    /// The cost of the stock the line took out (`cost_base`).
    pub cost_out: i64,
    /// The value of the stock the line brought in (`subtotal_base`).
    pub value_in: i64,
}

/// The shrinkage of a range.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shrinkage {
    /// By product; products whose lines net to nothing are left out.
    pub by_product: BTreeMap<Option<Uuid>, ShrinkageFigures>,
    pub total: i64,
    pub unclassified: Vec<UnclassifiedLine>,
}

fn signed(sign: i8, amount: i64) -> Result<i64, CoreError> {
    i64::from(sign)
        .checked_mul(amount)
        .ok_or(CoreError::Overflow)
}

fn signed_quantity(sign: i8, quantity: Quantity) -> Result<Quantity, CoreError> {
    if sign < 0 {
        Quantity::ZERO.checked_sub(quantity)
    } else {
        Ok(quantity)
    }
}

/// Adds up the inventory adjustment `lines` of a range: lines with `adjustment_kind =
/// shrinkage` by product (`sign × cost_base`, which is what the adjustment posted to
/// Shrinkage, so the total equals the income statement's shrinkage line); lines without a kind
/// listed apart; `count` lines left out.
pub fn shrinkage(lines: &[ReportLine]) -> Result<Shrinkage, ApiError> {
    let fail = |error| data_error("shrinkage", error);
    let mut result = Shrinkage::default();
    for row in lines {
        if row.kind != OperationKind::InventoryAdjustment {
            return Err(ApiError::Backend(format!(
                "shrinkage: unexpected operation kind {}",
                row.kind.key()
            )));
        }
        let quantity =
            signed_quantity(row.sign, row.line.quantity.unwrap_or(Quantity::ZERO)).map_err(fail)?;
        match row.line.adjustment_kind {
            Some(AdjustmentKind::Shrinkage) => {
                let amount = signed(row.sign, row.line.cost_base).map_err(fail)?;
                let figures =
                    result
                        .by_product
                        .entry(row.line.product_id)
                        .or_insert(ShrinkageFigures {
                            quantity: Quantity::ZERO,
                            amount: 0,
                        });
                figures.quantity = figures.quantity.checked_add(quantity).map_err(fail)?;
                figures.amount = figures
                    .amount
                    .checked_add(amount)
                    .ok_or_else(|| fail(CoreError::Overflow))?;
                result.total = result
                    .total
                    .checked_add(amount)
                    .ok_or_else(|| fail(CoreError::Overflow))?;
            }
            Some(AdjustmentKind::Count) => {}
            None => result.unclassified.push(UnclassifiedLine {
                date: row.date,
                operation_id: row.operation_id,
                product_id: row.line.product_id,
                quantity,
                cost_out: signed(row.sign, row.line.cost_base).map_err(fail)?,
                value_in: signed(row.sign, row.line.subtotal_base).map_err(fail)?,
            }),
        }
    }
    result
        .by_product
        .retain(|_, figures| figures.quantity != Quantity::ZERO || figures.amount != 0);
    Ok(result)
}

/// The inventory report's figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    /// What was in stock at the end of `as_of`, by product id.
    pub stock: Vec<StockRow>,
    pub total_value: i64,
    /// The total value at the end of the previous period, when asked for.
    pub previous_total_value: Option<i64>,
    /// The shrinkage of the report's range.
    pub shrinkage: Shrinkage,
}

fn total_value(stock: &[StockRow]) -> Result<i64, ApiError> {
    stock.iter().try_fold(0i64, |sum, row| {
        sum.checked_add(row.value_base)
            .ok_or_else(|| data_error("inventory value", CoreError::Overflow))
    })
}

/// Adds up the value of the stock by product kind: only the kinds in `rows`, in
/// [`ProductKind::ALL`] order. The totals add up to the value of every row.
pub fn value_by_kind(rows: &[(ProductKind, i64)]) -> Result<Vec<(ProductKind, i64)>, ApiError> {
    let mut totals = Vec::new();
    for kind in ProductKind::ALL {
        let mut values = rows
            .iter()
            .filter(|(of, _)| of == kind)
            .map(|(_, value)| *value)
            .peekable();
        if values.peek().is_none() {
            continue;
        }
        let total = values
            .try_fold(0i64, i64::checked_add)
            .ok_or_else(|| data_error("inventory value by kind", CoreError::Overflow))?;
        totals.push((*kind, total));
    }
    Ok(totals)
}

/// The stock at `as_of` ([`ReportReader::stock_at`]), its total value, the total value at
/// `previous_end` when given, and the shrinkage of `range` from its inventory adjustment lines
/// ([`ReportReader::report_lines`]), all from one snapshot.
pub async fn inventory(
    reader: &mut dyn ReportReader,
    as_of: NaiveDate,
    range: DateRange,
    previous_end: Option<NaiveDate>,
) -> Result<Inventory, ApiError> {
    let stock = reader.stock_at(as_of).await?;
    let total_value = total_value(&stock)?;
    let previous_total_value = match previous_end {
        Some(end) => Some(self::total_value(&reader.stock_at(end).await?)?),
        None => None,
    };
    let lines = reader
        .report_lines(range, &[OperationKind::InventoryAdjustment])
        .await?;
    Ok(Inventory {
        stock,
        total_value,
        previous_total_value,
        shrinkage: shrinkage(&lines)?,
    })
}

#[cfg(test)]
mod tests {
    use gridflow_core::TaxTreatment;
    use gridflow_store::OperationLine;

    use super::*;

    fn q(milli: i64) -> Quantity {
        Quantity::from_milli(milli)
    }

    #[test]
    fn unit_cost_rounds_half_away_from_zero() {
        assert_eq!(unit_cost(751, q(750)).unwrap(), Some(1_001));
        assert_eq!(unit_cost(1_000, q(3_000)).unwrap(), Some(333));
        assert_eq!(unit_cost(5, q(2_000)).unwrap(), Some(3));
        assert_eq!(unit_cost(-5, q(2_000)).unwrap(), Some(-3));
        assert_eq!(unit_cost(5, q(-2_000)).unwrap(), Some(-3));
        assert_eq!(unit_cost(7, q(2_000)).unwrap(), Some(4));
        assert_eq!(unit_cost(100, Quantity::ZERO).unwrap(), None);
        assert_eq!(
            unit_cost(i64::MAX, q(1_000)).unwrap(),
            Some(i64::MAX),
            "no intermediate overflow"
        );
        assert!(matches!(
            unit_cost(i64::MAX, q(1)),
            Err(ApiError::Backend(_))
        ));
    }

    fn row(
        sign: i8,
        product: u128,
        kind: Option<AdjustmentKind>,
        quantity: i64,
        cost: i64,
        value: i64,
    ) -> ReportLine {
        ReportLine {
            date: NaiveDate::from_ymd_opt(2027, 3, 5).unwrap(),
            operation_id: Uuid::from_u128(99),
            kind: OperationKind::InventoryAdjustment,
            sign,
            line: OperationLine {
                operation_id: Uuid::from_u128(99),
                line_no: 0,
                product_id: Some(Uuid::from_u128(product)),
                category_id: None,
                fixed_asset_id: None,
                description: String::new(),
                quantity: Some(q(quantity)),
                unit_price: None,
                subtotal: value,
                treatment: TaxTreatment::Exempt,
                tax: 0,
                total: value,
                subtotal_base: value,
                tax_base: 0,
                cost_base: cost,
                source: None,
                adjustment_kind: kind,
                production_role: None,
            },
        }
    }

    #[test]
    fn shrinkage_counts_only_shrinkage_lines_and_lists_unclassified_apart() {
        let lines = [
            row(1, 1, Some(AdjustmentKind::Shrinkage), 5_000, 5_000, 0),
            row(1, 2, Some(AdjustmentKind::Shrinkage), 1_000, 500, 0),
            row(-1, 2, Some(AdjustmentKind::Shrinkage), 1_000, 500, 0),
            row(1, 1, Some(AdjustmentKind::Count), 2_000, 2_000, 0),
            row(1, 3, None, 1_000, 0, 450),
            row(-1, 3, None, 2_000, 900, 0),
        ];
        let result = shrinkage(&lines).unwrap();
        assert_eq!(result.total, 5_000);
        assert_eq!(
            result.by_product.into_iter().collect::<Vec<_>>(),
            vec![(
                Some(Uuid::from_u128(1)),
                ShrinkageFigures {
                    quantity: q(5_000),
                    amount: 5_000
                }
            )]
        );
        let unclassified: Vec<(i64, i64, i64)> = result
            .unclassified
            .iter()
            .map(|line| (line.quantity.milli(), line.cost_out, line.value_in))
            .collect();
        assert_eq!(unclassified, vec![(1_000, 0, 450), (-2_000, -900, 0)]);
    }

    #[test]
    fn shrinkage_refuses_other_kinds() {
        let mut line = row(1, 1, None, 1, 1, 0);
        line.kind = OperationKind::Sale;
        assert!(matches!(shrinkage(&[line]), Err(ApiError::Backend(_))));
    }
}
