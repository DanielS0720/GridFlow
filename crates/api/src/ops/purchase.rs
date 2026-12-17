//! Purchases of goods for stock, on credit or for cash.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, Currency, EntryBuilder, Money, Quantity, SystemAccount, TaxTreatment, split_paid,
};
use gridflow_store::{
    Direction, InventoryLayer, OpenItem, OpenItemKind, OperationDetail, OperationKind,
    OperationLine, Product, ProductKind, SerialItem, SerialMovement, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::settlement::{plan_settlement, write_settlement};
use crate::ops::{LineMoney, PaymentTerms, PostingContext, checked_sum, referenced};
use crate::validate;

const MAX_LINES: usize = 200;
const UNIT_MILLI: i64 = 1_000;

/// A purchase of goods for stock.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The supplier: an active contact.
    pub contact_id: Option<Uuid>,
    /// The ISO 4217 code of the document currency of every amount below.
    #[schema(example = "MXN")]
    pub currency: String,
    /// The exchange rate to the base currency, a decimal string with up to 6 decimals. Required
    /// for a foreign currency, refused for the base currency.
    #[schema(example = "17.500000")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    pub memo: Option<String>,
    pub payment: PaymentTerms,
    /// 1 to 200 lines.
    pub lines: Vec<PurchaseLine>,
}

/// One product bought.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseLine {
    /// An active product that is not a service.
    pub product_id: Uuid,
    /// A positive decimal string with up to 3 decimals; whole for serial-tracked products.
    #[schema(value_type = String, example = "2")]
    pub quantity: Quantity,
    /// The price of one unit before tax, in minor units of the document currency.
    #[schema(example = 50000)]
    pub unit_price: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub tax: TaxTreatment,
    /// For a serial-tracked product, exactly `quantity` new serial numbers (trimmed, 1 to 64
    /// characters, no repeats). Refused for other products.
    pub serials: Option<Vec<String>>,
}

/// Something worth a look that did not stop the operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Warning {
    /// `serial_suggested`: the product's unit cost is above the serial-number threshold of the
    /// settings, so tracking it by serial number is suggested.
    #[schema(example = "serial_suggested")]
    pub code: String,
    pub product_id: Uuid,
}

/// A request line after the checks that need no stored data.
struct CheckedLine {
    product_id: Uuid,
    quantity: Quantity,
    unit_price: i64,
    tax: TaxTreatment,
    serials: Vec<String>,
}

fn invalid<T>(message: &str) -> Result<T, ApiError> {
    Err(ApiError::Validation(message.to_owned()))
}

fn check_request(request: &PurchaseRequest) -> Result<(String, Vec<CheckedLine>), ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;
    if request.lines.is_empty() || request.lines.len() > MAX_LINES {
        return invalid("a purchase needs 1 to 200 lines");
    }
    if let PaymentTerms::Credit {
        due_date: Some(due),
    } = request.payment
        && due < request.date
    {
        return invalid("payment.due_date must not be before the date");
    }
    let mut seen = HashSet::new();
    let mut lines = Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        if !line.quantity.is_positive() {
            return invalid("each line's quantity must be positive");
        }
        if line.unit_price < 0 {
            return invalid("unit_price must not be negative");
        }
        let mut serials = Vec::new();
        for raw in line.serials.iter().flatten() {
            let serial = validate::serial(raw)?;
            if !seen.insert((line.product_id, serial.clone())) {
                return invalid("a serial number is repeated");
            }
            serials.push(serial);
        }
        lines.push(CheckedLine {
            product_id: line.product_id,
            quantity: line.quantity,
            unit_price: line.unit_price,
            tax: line.tax,
            serials,
        });
    }
    Ok((memo, lines))
}

fn check_product(product: &Product, line: &CheckedLine) -> Result<(), ApiError> {
    if !product.active {
        return invalid("each product must be active");
    }
    if product.kind == ProductKind::Service {
        return invalid("services cannot be purchased for stock");
    }
    if !product.serial_tracked {
        if !line.serials.is_empty() {
            return invalid("serials are only accepted for serial-tracked products");
        }
        return Ok(());
    }
    if !line.quantity.is_whole() {
        return invalid("serial-tracked products take whole quantities");
    }
    if line.serials.len() as i64 != line.quantity.milli() / UNIT_MILLI {
        return invalid("a serial-tracked line needs one serial number per unit");
    }
    Ok(())
}

/// Whether the unit cost `subtotal_base / quantity` is above `threshold`, compared exactly.
fn above_threshold(subtotal_base: i64, quantity: Quantity, threshold: i64) -> bool {
    i128::from(subtotal_base) * i128::from(UNIT_MILLI)
        > i128::from(threshold) * i128::from(quantity.milli())
}

/// Records a purchase: validate → begin → lock products, read serials → compute → record →
/// layers, serial items, the payable and, for cash, its payment → commit.
pub async fn purchase(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: PurchaseRequest,
) -> Result<(OperationDetail, Vec<Warning>), ApiError> {
    let (memo, lines) = check_request(&request)?;
    let currency = Currency::parse(request.currency.trim())
        .map_err(|_| ApiError::Validation("currency must be a known ISO 4217 code".into()))?;

    let mut ctx = PostingContext::begin(store, user_id).await?;
    ctx.check_date(request.date)?;
    let rate = ctx.doc_currency(currency, request.rate.as_deref())?;
    if let Some(id) = request.contact_id
        && !referenced(ctx.tx.contact(id).await, "contact_id")?.active
    {
        return invalid("contact_id must be an active contact");
    }
    let ids: Vec<Uuid> = lines.iter().map(|line| line.product_id).collect();
    let products: HashMap<Uuid, Product> =
        referenced(ctx.tx.lock_products(&ids).await, "product_id")?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
    let mut serials_by_product: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
    for line in &lines {
        check_product(&products[&line.product_id], line)?;
        serials_by_product
            .entry(line.product_id)
            .or_default()
            .extend(line.serials.iter().cloned());
    }
    for (product_id, serials) in &serials_by_product {
        if !serials.is_empty() && !ctx.tx.serial_items(*product_id, serials).await?.is_empty() {
            return Err(ApiError::Conflict("serial_taken"));
        }
    }
    let cash_account = match &request.payment {
        PaymentTerms::Cash {
            money_account_id, ..
        } => Some(referenced(
            ctx.tx.money_account(*money_account_id).await,
            "payment.money_account_id",
        )?),
        PaymentTerms::Credit { .. } => None,
    };

    let mut op = ctx.new_operation(
        OperationKind::Purchase,
        request.date,
        request.contact_id,
        currency,
        rate,
        memo.clone(),
    );
    let mut entry = EntryBuilder::new(request.date, memo);
    let mut op_lines = Vec::with_capacity(lines.len());
    let mut money = Vec::with_capacity(lines.len());
    let mut warnings: Vec<Warning> = Vec::new();
    for (line_no, line) in lines.iter().enumerate() {
        let product = &products[&line.product_id];
        let subtotal = line.quantity.times_price(line.unit_price)?;
        if subtotal <= 0 {
            return invalid("each line's quantity times unit_price must be positive");
        }
        let amounts: LineMoney = ctx.money_line(Money::new(subtotal, currency), line.tax, rate)?;
        entry.add(
            AccountRef::System(SystemAccount::Inventory),
            None,
            amounts.subtotal_base,
        );
        if !product.serial_tracked
            && ctx.settings.serial_threshold.is_some_and(|threshold| {
                above_threshold(amounts.subtotal_base, line.quantity, threshold)
            })
            && !warnings.iter().any(|w| w.product_id == product.id)
        {
            warnings.push(Warning {
                code: "serial_suggested".into(),
                product_id: product.id,
            });
        }
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no: i32::try_from(line_no).expect("at most 200 lines"),
            product_id: Some(product.id),
            category_id: None,
            fixed_asset_id: None,
            description: product.name.clone(),
            quantity: Some(line.quantity),
            unit_price: Some(line.unit_price),
            subtotal: amounts.subtotal,
            treatment: line.tax,
            tax: amounts.tax,
            total: amounts.total,
            subtotal_base: amounts.subtotal_base,
            tax_base: amounts.tax_base,
            cost_base: 0,
            source: None,
        });
        money.push(amounts);
    }
    let total = checked_sum(money.iter().map(|m| m.total))?;
    let tax_base = checked_sum(money.iter().map(|m| m.tax_base))?;
    let total_base = checked_sum(
        money
            .iter()
            .map(LineMoney::total_base)
            .collect::<Result<Vec<_>, _>>()?,
    )?;
    entry
        .add(
            AccountRef::System(SystemAccount::VatInputPending),
            None,
            tax_base,
        )
        .add(
            AccountRef::System(SystemAccount::AccountsPayable),
            None,
            -total_base,
        );

    let payable = OpenItem {
        id: Uuid::now_v7(),
        operation_id: op.id,
        kind: OpenItemKind::Payable,
        contact_id: request.contact_id,
        currency,
        due_date: match request.payment {
            PaymentTerms::Credit { due_date } => due_date,
            PaymentTerms::Cash { .. } => None,
        },
        original: total,
        outstanding: total,
        outstanding_base: total_base,
        vat_pending_base: tax_base,
        active: true,
    };
    let payment = match (&request.payment, &cash_account) {
        (PaymentTerms::Cash { amount, .. }, Some(account)) => {
            let amount = match amount {
                Some(amount) => *amount,
                None if account.currency == currency => total,
                None => {
                    return invalid(
                        "payment.amount is required when the money account is not in the document currency",
                    );
                }
            };
            let settle_rate = if account.currency == currency {
                rate
            } else {
                None
            };
            Some(plan_settlement(
                &mut entry,
                ctx.base(),
                OpenItemKind::Payable,
                account,
                amount,
                settle_rate,
                &[(payable.clone(), total)],
            )?)
        }
        _ => None,
    };

    ctx.record(&mut op, &op_lines, entry).await?;
    let mut movements = Vec::new();
    for (line, op_line) in lines.iter().zip(&op_lines) {
        if line.serials.is_empty() {
            ctx.tx
                .insert_layer(&InventoryLayer {
                    id: Uuid::now_v7(),
                    product_id: line.product_id,
                    operation_id: op.id,
                    line_no: op_line.line_no,
                    date: op.date,
                    qty_in: line.quantity,
                    cost_in: op_line.subtotal_base,
                    qty_remaining: line.quantity,
                    cost_remaining: op_line.subtotal_base,
                    active: true,
                })
                .await?;
            continue;
        }
        let costs = split_paid(op_line.subtotal_base, &vec![1; line.serials.len()])?;
        for (serial, cost) in line.serials.iter().zip(costs) {
            let item = SerialItem {
                id: Uuid::now_v7(),
                product_id: line.product_id,
                serial: serial.clone(),
                cost,
                status: SerialStatus::InStock,
            };
            ctx.tx.insert_serial_item(&item).await?;
            movements.push(SerialMovement {
                serial_item_id: item.id,
                operation_id: op.id,
                line_no: op_line.line_no,
                direction: Direction::In,
                cost,
            });
        }
    }
    if !movements.is_empty() {
        ctx.tx.insert_serial_movements(&movements).await?;
    }
    ctx.tx.insert_open_item(&payable).await?;
    if let Some(pending) = payment {
        write_settlement(&mut ctx, op.id, pending).await?;
    }
    let detail = ctx.commit(op.id).await?;
    Ok((detail, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_threshold_compares_the_exact_unit_cost() {
        let units = |n: i64| Quantity::from_milli(n * 1000);
        assert!(above_threshold(6_000_000, units(1), 5_000_000));
        assert!(!above_threshold(10_000_000, units(2), 5_000_000));
        assert!(above_threshold(10_000_001, units(2), 5_000_000));
        assert!(above_threshold(
            2_500_001,
            Quantity::from_milli(500),
            5_000_000
        ));
        assert!(!above_threshold(i64::MAX, units(i64::MAX / 1000), i64::MAX));
    }
}
