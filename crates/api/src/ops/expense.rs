//! Expenses: costs and taxes posted to income statement categories, on credit or for cash.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{AccountRef, EntryBuilder, Money, SystemAccount, TaxTreatment};
use gridflow_store::{Category, OpenItem, OpenItemKind, OperationKind, OperationLine, Store};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{
    Totals, cash_account, check_contact, check_header, due_date, invalid, parse_currency,
    plan_full_settlement,
};
use crate::ops::settlement::write_settlement;
use crate::ops::{Actor, LineMoney, PaymentTerms, Posted, PostingContext, referenced};
use crate::validate;

/// An expense: what the business spent on services, taxes, fees and the like.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The supplier: an active contact.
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
    pub lines: Vec<ExpenseLine>,
}

/// One cost, posted to the account of its category's level.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseLine {
    /// An active category of an expense level: `cost_of_sales`, `operating_expenses`,
    /// `other_expenses` or `income_tax`.
    pub category_id: Uuid,
    /// 1 to 200 characters after trimming.
    #[schema(example = "Renta de oficina")]
    pub description: String,
    /// The amount before tax, in minor units of the document currency; greater than zero.
    #[schema(example = 1_000_000)]
    pub subtotal: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub tax: TaxTreatment,
}

/// A request line after the checks that need no stored data: description trimmed.
struct CheckedLine {
    category_id: Uuid,
    description: String,
    subtotal: i64,
    tax: TaxTreatment,
}

/// Checks what an expense can be checked on without the store: the header, and for each line a
/// trimmed description and a positive subtotal. Returns the trimmed memo and the lines.
fn check_request(request: &ExpenseRequest) -> Result<(String, Vec<CheckedLine>), ApiError> {
    let memo = check_header(
        "expense",
        request.memo.as_deref(),
        request.date,
        &request.payment,
        request.lines.len(),
    )?;
    let mut lines = Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        let description = validate::line_description(&line.description)?;
        if line.subtotal <= 0 {
            return invalid("each line's subtotal must be positive");
        }
        lines.push(CheckedLine {
            category_id: line.category_id,
            description,
            subtotal: line.subtotal,
            tax: line.tax,
        });
    }
    Ok((memo, lines))
}

/// Only an active category of an expense level can take an expense.
fn check_category(category: &Category) -> Result<(), ApiError> {
    if !category.active {
        return invalid("each category must be active");
    }
    if !category.level.is_expense() {
        return invalid("each category must be of an expense level");
    }
    Ok(())
}

/// Records an expense: validate → begin → read categories, contact and money account → compute →
/// record → the payable and, for cash, its payment → commit.
pub async fn expense(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: ExpenseRequest,
) -> Result<Posted, ApiError> {
    let (memo, lines) = check_request(&request)?;
    let currency = parse_currency(&request.currency)?;

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(request.date)?;
    let rate = ctx.doc_currency(currency, request.rate.as_deref())?;
    check_contact(&mut ctx, request.contact_id).await?;
    let mut categories: HashMap<Uuid, Category> = HashMap::new();
    for line in &lines {
        if !categories.contains_key(&line.category_id) {
            let category = referenced(ctx.tx.category(line.category_id).await, "category_id")?;
            check_category(&category)?;
            categories.insert(category.id, category);
        }
    }
    let cash_account = cash_account(&mut ctx, &request.payment).await?;

    let mut op = ctx.new_operation(
        OperationKind::Expense,
        request.date,
        request.contact_id,
        currency,
        rate,
        memo.clone(),
    );
    let mut entry = EntryBuilder::new(request.date, memo);
    let mut op_lines = Vec::with_capacity(lines.len());
    let mut money = Vec::with_capacity(lines.len());
    for (line_no, line) in lines.into_iter().enumerate() {
        let category = &categories[&line.category_id];
        let amounts: LineMoney =
            ctx.money_line(Money::new(line.subtotal, currency), line.tax, rate)?;
        entry.add(
            AccountRef::System(category.level.account()),
            Some(category.id),
            amounts.subtotal_base,
        );
        op_lines.push(OperationLine {
            operation_id: op.id,
            line_no: i32::try_from(line_no).expect("at most 200 lines"),
            product_id: None,
            category_id: Some(category.id),
            fixed_asset_id: None,
            description: line.description,
            quantity: None,
            unit_price: None,
            subtotal: amounts.subtotal,
            treatment: line.tax,
            tax: amounts.tax,
            total: amounts.total,
            subtotal_base: amounts.subtotal_base,
            tax_base: amounts.tax_base,
            cost_base: 0,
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
        due_date: due_date(&request.payment),
        original: total,
        outstanding: total,
        outstanding_base: total_base,
        vat_pending_base: tax_base,
        active: true,
    };
    let payment = plan_full_settlement(
        &mut entry,
        ctx.base(),
        OpenItemKind::Payable,
        &request.payment,
        cash_account.as_ref(),
        rate,
        &payable,
    )?;

    ctx.record(&mut op, &op_lines, entry).await?;
    ctx.tx.insert_open_item(&payable).await?;
    if let Some(pending) = payment {
        write_settlement(&mut ctx, op.id, pending).await?;
    }
    ctx.finish(op.id).await
}
