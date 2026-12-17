//! Sales of goods and services, on credit or for cash.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, CoreError, EntryBuilder, Layer, Money, Quantity, SystemAccount, Take, TaxTreatment,
    take_fifo,
};
use gridflow_store::{
    Consumption, Direction, InventoryLayer, OpenItem, OpenItemKind, OperationDetail, OperationKind,
    OperationLine, Product, ProductKind, SerialItem, SerialMovement, SerialStatus, Store,
};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{
    CheckedLine, LineInput, Totals, cash_account, check_active, check_contact, check_document,
    check_serials, due_date, invalid, parse_currency, plan_full_settlement,
};
use crate::ops::settlement::write_settlement;
use crate::ops::{LineMoney, PaymentTerms, PostingContext, checked_sum, referenced};

/// A sale of goods or services.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaleRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The customer: an active contact.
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
    pub lines: Vec<SaleLine>,
}

/// One product or service sold.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaleLine {
    /// An active product or service.
    pub product_id: Uuid,
    /// A positive decimal string with up to 3 decimals; whole for serial-tracked products.
    #[schema(value_type = String, example = "2")]
    pub quantity: Quantity,
    /// The price of one unit before tax, in minor units of the document currency.
    #[schema(example = 150000)]
    pub unit_price: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub tax: TaxTreatment,
    /// For a serial-tracked product, exactly `quantity` distinct serial numbers (trimmed, 1 to
    /// 64 characters) of units that are in stock. Refused for other products.
    pub serials: Option<Vec<String>>,
}

impl<'a> From<&'a SaleLine> for LineInput<'a> {
    fn from(line: &'a SaleLine) -> Self {
        LineInput {
            product_id: line.product_id,
            quantity: line.quantity,
            unit_price: line.unit_price,
            tax: line.tax,
            serials: line.serials.as_deref(),
        }
    }
}

/// Whether a product's sales take goods out of stock: everything but services.
fn moves_stock(product: &Product) -> bool {
    product.kind != ProductKind::Service
}

/// Takes `quantity` from `layers`, oldest first, and leaves the layers as they stand afterwards,
/// so a later line of the same sale takes from what this one left. Not enough stock is
/// `409 insufficient_stock`, naming `product` and what is available.
fn take_from_layers(
    layers: &mut [InventoryLayer],
    quantity: Quantity,
    product: &str,
) -> Result<Vec<Take>, ApiError> {
    let view: Vec<Layer> = layers
        .iter()
        .map(|layer| Layer {
            id: layer.id,
            qty_remaining: layer.qty_remaining,
            cost_remaining: layer.cost_remaining,
        })
        .collect();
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

/// Records a sale: validate → begin → lock products, read serial items and layers → compute →
/// record → layers, consumptions, serial items and movements, the receivable and, for cash, its
/// collection → commit.
pub async fn sale(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: SaleRequest,
) -> Result<OperationDetail, ApiError> {
    let inputs: Vec<LineInput<'_>> = request.lines.iter().map(LineInput::from).collect();
    let (memo, lines) = check_document(
        "sale",
        request.memo.as_deref(),
        request.date,
        &request.payment,
        &inputs,
    )?;
    let currency = parse_currency(&request.currency)?;

    let mut ctx = PostingContext::begin(store, user_id).await?;
    ctx.check_date(request.date)?;
    let rate = ctx.doc_currency(currency, request.rate.as_deref())?;
    check_contact(&mut ctx, request.contact_id).await?;
    let ids: Vec<Uuid> = lines.iter().map(|line| line.product_id).collect();
    let products: HashMap<Uuid, Product> =
        referenced(ctx.tx.lock_products(&ids).await, "product_id")?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
    let mut serials_by_product: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
    for line in &lines {
        let product = &products[&line.product_id];
        check_product(product, line)?;
        serials_by_product
            .entry(line.product_id)
            .or_default()
            .extend(line.serials.iter().cloned());
    }
    let mut units: HashMap<Uuid, HashMap<String, SerialItem>> = HashMap::new();
    for (product_id, serials) in &serials_by_product {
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
    let mut layers: HashMap<Uuid, Vec<InventoryLayer>> = HashMap::new();
    for line in &lines {
        let product = &products[&line.product_id];
        if moves_stock(product) && !product.serial_tracked && !layers.contains_key(&product.id) {
            layers.insert(product.id, ctx.tx.open_layers(product.id).await?);
        }
    }
    let cash_account = cash_account(&mut ctx, &request.payment).await?;

    let mut op = ctx.new_operation(
        OperationKind::Sale,
        request.date,
        request.contact_id,
        currency,
        rate,
        memo.clone(),
    );
    let mut entry = EntryBuilder::new(request.date, memo);
    let mut op_lines = Vec::with_capacity(lines.len());
    let mut money = Vec::with_capacity(lines.len());
    let mut consumptions: Vec<Consumption> = Vec::new();
    let mut movements: Vec<SerialMovement> = Vec::new();
    let mut sold: Vec<Uuid> = Vec::new();
    let mut touched: BTreeSet<Uuid> = BTreeSet::new();
    for (line_no, line) in lines.iter().enumerate() {
        let product = &products[&line.product_id];
        let line_no = i32::try_from(line_no).expect("at most 200 lines");
        let subtotal = line.quantity.times_price(line.unit_price)?;
        if subtotal <= 0 {
            return invalid("each line's quantity times unit_price must be positive");
        }
        let amounts: LineMoney = ctx.money_line(Money::new(subtotal, currency), line.tax, rate)?;
        let cost = if !moves_stock(product) {
            0
        } else if product.serial_tracked {
            let mut costs = Vec::with_capacity(line.serials.len());
            for serial in &line.serials {
                let item = units
                    .get(&product.id)
                    .and_then(|found| found.get(serial))
                    .filter(|item| item.status == SerialStatus::InStock)
                    .ok_or(ApiError::Conflict("serial_unavailable"))?;
                costs.push(item.cost);
                sold.push(item.id);
                movements.push(SerialMovement {
                    serial_item_id: item.id,
                    operation_id: op.id,
                    line_no,
                    direction: Direction::Out,
                    cost: item.cost,
                });
            }
            checked_sum(costs)?
        } else {
            let available = layers
                .get_mut(&product.id)
                .ok_or_else(|| ApiError::Backend("layers of a product were not read".into()))?;
            let takes = take_from_layers(available, line.quantity, &product.name)?;
            for take in &takes {
                touched.insert(take.layer_id);
                consumptions.push(Consumption {
                    operation_id: op.id,
                    line_no,
                    layer_id: take.layer_id,
                    quantity: take.qty,
                    cost: take.cost,
                });
            }
            checked_sum(takes.iter().map(|take| take.cost))?
        };
        entry
            .add(
                AccountRef::System(SystemAccount::Revenue),
                product.revenue_category_id,
                -amounts.subtotal_base,
            )
            .add(AccountRef::System(SystemAccount::CostOfSales), None, cost)
            .add(AccountRef::System(SystemAccount::Inventory), None, -cost);
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no,
            product_id: Some(product.id),
            category_id: product.revenue_category_id,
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
            cost_base: cost,
            source: None,
        });
        money.push(amounts);
    }
    let Totals {
        total,
        tax_base,
        total_base,
    } = Totals::of(&money)?;
    entry
        .add(
            AccountRef::System(SystemAccount::VatOutputPending),
            None,
            -tax_base,
        )
        .add(
            AccountRef::System(SystemAccount::AccountsReceivable),
            None,
            total_base,
        );

    let receivable = OpenItem {
        id: Uuid::now_v7(),
        operation_id: op.id,
        kind: OpenItemKind::Receivable,
        contact_id: request.contact_id,
        currency,
        due_date: due_date(&request.payment),
        original: total,
        outstanding: total,
        outstanding_base: total_base,
        vat_pending_base: tax_base,
        active: true,
    };
    let collection = plan_full_settlement(
        &mut entry,
        ctx.base(),
        OpenItemKind::Receivable,
        &request.payment,
        cash_account.as_ref(),
        rate,
        &receivable,
    )?;

    ctx.record(&mut op, &op_lines, entry).await?;
    let mut used: Vec<&InventoryLayer> = layers
        .values()
        .flatten()
        .filter(|layer| touched.contains(&layer.id))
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
    if !consumptions.is_empty() {
        ctx.tx.insert_consumptions(&consumptions).await?;
    }
    for id in sold {
        ctx.tx
            .set_serial_status(id, SerialStatus::Sold, None)
            .await?;
    }
    if !movements.is_empty() {
        ctx.tx.insert_serial_movements(&movements).await?;
    }
    ctx.tx.insert_open_item(&receivable).await?;
    if let Some(pending) = collection {
        write_settlement(&mut ctx, op.id, pending).await?;
    }
    ctx.commit(op.id).await
}

fn check_product(product: &Product, line: &CheckedLine) -> Result<(), ApiError> {
    check_active(product)?;
    check_serials(product, line)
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
        let first = take_from_layers(&mut layers, Quantity::from_milli(3000), "Cable").unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].cost, 1500);
        let second = take_from_layers(&mut layers, Quantity::from_milli(4000), "Cable").unwrap();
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
        take_from_layers(&mut layers, Quantity::from_milli(1500), "USB cable").unwrap();
        let error =
            take_from_layers(&mut layers, Quantity::from_milli(1000), "USB cable").unwrap_err();
        assert_eq!(
            error.to_string(),
            "insufficient stock for USB cable: 0.5 available"
        );
        assert_eq!(layers[0].qty_remaining, Quantity::from_milli(500));
    }
}
