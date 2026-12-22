//! Sales of goods and services, on credit or for cash.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{AccountRef, EntryBuilder, Money, Quantity, SystemAccount, TaxTreatment};
use gridflow_store::{
    OpenItem, OpenItemKind, OperationKind, OperationLine, Product, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{
    CheckedLine, LineInput, Totals, cash_account, check_active, check_contact, check_document,
    check_serials, due_date, invalid, parse_currency, plan_full_settlement,
};
use crate::ops::settlement::write_settlement;
use crate::ops::stock::{StockOut, read_units};
use crate::ops::{Actor, LineMoney, PaymentTerms, Posted, PostingContext, referenced};

/// A sale of goods or services.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaleRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The customer: an active contact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Uuid>,
    /// The ISO 4217 code of the document currency of every amount below.
    #[schema(example = "MXN")]
    pub currency: String,
    /// The exchange rate to the base currency, a decimal string with up to 6 decimals. Required
    /// for a foreign currency, refused for the base currency.
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    pub payment: PaymentTerms,
    /// 1 to 200 lines.
    pub lines: Vec<SaleLine>,
}

/// One product or service sold.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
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

/// Records a sale: validate → begin → lock products, read serial items and layers → compute →
/// record → layers, consumptions, serial items and movements, the receivable and, for cash, its
/// collection → commit.
pub async fn sale(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: SaleRequest,
) -> Result<Posted, ApiError> {
    let inputs: Vec<LineInput<'_>> = request.lines.iter().map(LineInput::from).collect();
    let (memo, lines) = check_document(
        "sale",
        request.memo.as_deref(),
        request.date,
        &request.payment,
        &inputs,
    )?;
    let currency = parse_currency(&request.currency)?;

    let mut ctx = PostingContext::begin(store, actor).await?;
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
    for (index, line) in lines.iter().enumerate() {
        let product = &products[&line.product_id];
        check_product(index, product, line)?;
        serials_by_product
            .entry(line.product_id)
            .or_default()
            .extend(line.serials.iter().cloned());
    }
    let units = read_units(&mut ctx, &serials_by_product).await?;
    let mut out = StockOut::read(
        &mut ctx,
        &products,
        ids.iter().copied(),
        &units,
        request.date,
    )
    .await?;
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
    for (index, line) in lines.iter().enumerate() {
        let product = &products[&line.product_id];
        let line_no = i32::try_from(index).expect("at most 200 lines");
        let subtotal = line.quantity.times_price(line.unit_price)?;
        if subtotal <= 0 {
            return invalid("each line's quantity times unit_price must be positive");
        }
        let amounts: LineMoney = ctx.money_line(Money::new(subtotal, currency), line.tax, rate)?;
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
            adjustment_kind: None,
            production_role: None,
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
    out.write(&mut ctx, SerialStatus::Sold).await?;
    ctx.tx.insert_open_item(&receivable).await?;
    if let Some(pending) = collection {
        write_settlement(&mut ctx, op.id, pending).await?;
    }
    ctx.finish(op.id).await
}

fn check_product(index: usize, product: &Product, line: &CheckedLine) -> Result<(), ApiError> {
    check_active(product)?;
    check_serials(product, line.quantity, &line.serials).map_err(|error| error.at_line(index))
}
