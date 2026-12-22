//! Sales by category and by product of a range, from the sale, return and discount lines of one
//! report snapshot.

use std::collections::BTreeMap;

use gridflow_core::{CoreError, DateRange, Quantity, margin_bp};
use gridflow_store::{OperationKind, ReportLine, ReportReader};
use uuid::Uuid;

use super::income::data_error;
use crate::error::ApiError;

/// The operation kinds the sales report reads.
pub const SALES_KINDS: &[OperationKind] = &[
    OperationKind::Sale,
    OperationKind::CustomerReturn,
    OperationKind::SaleDiscount,
];

/// What a group of lines sold: net quantity, revenue and cost, in minor units of the base
/// currency. A return takes off its quantity, revenue and cost; a discount takes off revenue
/// only (it carries no quantity and no cost).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SalesFigures {
    pub quantity: Quantity,
    pub revenue: i64,
    pub cost: i64,
}

impl Default for SalesFigures {
    fn default() -> Self {
        SalesFigures {
            quantity: Quantity::ZERO,
            revenue: 0,
            cost: 0,
        }
    }
}

impl SalesFigures {
    /// Revenue less cost.
    pub fn gross_profit(&self) -> Result<i64, ApiError> {
        self.revenue
            .checked_sub(self.cost)
            .ok_or_else(|| data_error("gross profit", CoreError::Overflow))
    }

    /// Gross profit in basis points of revenue, `None` when revenue is not positive.
    pub fn margin_bp(&self) -> Result<Option<i64>, ApiError> {
        Ok(margin_bp(self.gross_profit()?, self.revenue))
    }

    fn add(&mut self, sign: i64, line: &ReportLine) -> Result<(), CoreError> {
        let quantity = line.line.quantity.unwrap_or(Quantity::ZERO);
        self.quantity = if sign > 0 {
            self.quantity.checked_add(quantity)?
        } else {
            self.quantity.checked_sub(quantity)?
        };
        let revenue = sign
            .checked_mul(line.line.subtotal_base)
            .ok_or(CoreError::Overflow)?;
        let cost = sign
            .checked_mul(line.line.cost_base)
            .ok_or(CoreError::Overflow)?;
        self.revenue = self
            .revenue
            .checked_add(revenue)
            .ok_or(CoreError::Overflow)?;
        self.cost = self.cost.checked_add(cost).ok_or(CoreError::Overflow)?;
        Ok(())
    }
}

/// The sales of a range, grouped by the line's revenue category and by its product (`None`
/// when the line has neither).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SalesBreakdown {
    pub by_category: BTreeMap<Option<Uuid>, SalesFigures>,
    pub by_product: BTreeMap<Option<Uuid>, SalesFigures>,
    pub total: SalesFigures,
}

/// `+1` for a sale, `-1` for a return or a discount, whose lines carry positive amounts.
fn kind_sign(kind: OperationKind) -> Result<i64, ApiError> {
    match kind {
        OperationKind::Sale => Ok(1),
        OperationKind::CustomerReturn | OperationKind::SaleDiscount => Ok(-1),
        other => Err(ApiError::Backend(format!(
            "sales report: unexpected operation kind {}",
            other.key()
        ))),
    }
}

/// Adds up `lines`: each counts `sign × kind sign` times its quantity, `subtotal_base` and
/// `cost_base`, where `sign` is the cancellation sign of [`ReportLine`]. Return and discount
/// lines copy the product and the category of the sale line they are about, so the line's own
/// ids are used.
pub fn tally(lines: &[ReportLine]) -> Result<SalesBreakdown, ApiError> {
    let mut breakdown = SalesBreakdown::default();
    for line in lines {
        let sign = i64::from(line.sign) * kind_sign(line.kind)?;
        let fail = |error| data_error("sales report", error);
        breakdown
            .by_category
            .entry(line.line.category_id)
            .or_default()
            .add(sign, line)
            .map_err(fail)?;
        breakdown
            .by_product
            .entry(line.line.product_id)
            .or_default()
            .add(sign, line)
            .map_err(fail)?;
        breakdown.total.add(sign, line).map_err(fail)?;
    }
    Ok(breakdown)
}

/// The sales of `range`, from one snapshot.
pub async fn sales(
    reader: &mut dyn ReportReader,
    range: DateRange,
) -> Result<SalesBreakdown, ApiError> {
    let lines = reader.report_lines(range, SALES_KINDS).await?;
    tally(&lines)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use gridflow_core::TaxTreatment;
    use gridflow_store::OperationLine;

    use super::*;

    fn report_line(
        kind: OperationKind,
        sign: i8,
        product: Option<Uuid>,
        quantity: Option<i64>,
        subtotal_base: i64,
        cost_base: i64,
    ) -> ReportLine {
        ReportLine {
            date: NaiveDate::from_ymd_opt(2027, 3, 1).unwrap(),
            operation_id: Uuid::from_u128(1),
            kind,
            sign,
            line: OperationLine {
                operation_id: Uuid::from_u128(1),
                line_no: 0,
                product_id: product,
                category_id: None,
                fixed_asset_id: None,
                description: String::new(),
                quantity: quantity.map(Quantity::from_milli),
                unit_price: None,
                subtotal: subtotal_base,
                treatment: TaxTreatment::Exempt,
                tax: 0,
                total: subtotal_base,
                subtotal_base,
                tax_base: 0,
                cost_base,
                source: None,
                adjustment_kind: None,
                production_role: None,
            },
        }
    }

    #[test]
    fn returns_discounts_and_cancellations_subtract() {
        let product = Some(Uuid::from_u128(9));
        let lines = [
            report_line(OperationKind::Sale, 1, product, Some(4_000), 10_000, 6_000),
            report_line(
                OperationKind::CustomerReturn,
                1,
                product,
                Some(1_000),
                2_500,
                1_500,
            ),
            report_line(OperationKind::SaleDiscount, 1, product, None, 500, 0),
            report_line(OperationKind::Sale, 1, None, Some(1_000), 700, 0),
            report_line(OperationKind::Sale, -1, None, Some(1_000), 700, 0),
            report_line(
                OperationKind::CustomerReturn,
                -1,
                product,
                Some(1_000),
                2_500,
                1_500,
            ),
        ];
        let breakdown = tally(&lines).unwrap();
        let figures = breakdown.by_product[&product];
        assert_eq!(figures.quantity, Quantity::from_milli(4_000));
        assert_eq!(figures.revenue, 9_500);
        assert_eq!(figures.cost, 6_000);
        assert_eq!(figures.gross_profit().unwrap(), 3_500);
        assert_eq!(figures.margin_bp().unwrap(), Some(3_684));
        assert_eq!(breakdown.by_product[&None], SalesFigures::default());
        assert_eq!(breakdown.by_category[&None].revenue, 9_500);
        assert_eq!(breakdown.total.revenue, 9_500);
    }

    #[test]
    fn other_kinds_are_a_server_fault() {
        let lines = [report_line(OperationKind::Purchase, 1, None, None, 1, 0)];
        assert!(matches!(tally(&lines), Err(ApiError::Backend(_))));
    }

    #[test]
    fn margin_is_none_without_revenue() {
        let figures = SalesFigures {
            quantity: Quantity::from_milli(-2_000),
            revenue: -400,
            cost: -160,
        };
        assert_eq!(figures.gross_profit().unwrap(), -240);
        assert_eq!(figures.margin_bp().unwrap(), None);
    }
}
