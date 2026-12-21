//! What purchases, sales and expenses share: the checks of a request that need no stored data,
//! the serial rules of a line, the contact and money-account reads, and planning the full payment
//! or collection of a cash document.

use std::collections::HashSet;

use chrono::NaiveDate;
use gridflow_core::{Currency, EntryBuilder, ExchangeRate, Quantity, TaxTreatment};
use gridflow_store::{MoneyAccount, OpenItem, OpenItemKind, Product};
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::settlement::{PendingSettlement, plan_settlement};
use crate::ops::{LineMoney, PaymentTerms, PostingContext, checked_sum, referenced};
use crate::validate;

pub const MAX_LINES: usize = 200;
pub const UNIT_MILLI: i64 = 1_000;

/// A `422` with a fixed message.
pub fn invalid<T>(message: &str) -> Result<T, ApiError> {
    Err(ApiError::Validation(message.to_owned()))
}

/// One request line as the shared checks see it.
pub struct LineInput<'a> {
    pub product_id: Uuid,
    pub quantity: Quantity,
    pub unit_price: i64,
    pub tax: TaxTreatment,
    pub serials: Option<&'a [String]>,
}

/// A request line after the checks that need no stored data: serial numbers trimmed.
pub struct CheckedLine {
    pub product_id: Uuid,
    pub quantity: Quantity,
    pub unit_price: i64,
    pub tax: TaxTreatment,
    pub serials: Vec<String>,
}

/// Checks the memo and that there are 1 to 200 lines (`line_count`) of what the request is
/// (`what`). Returns the trimmed memo.
pub fn check_memo_and_lines(
    what: &str,
    memo: Option<&str>,
    line_count: usize,
) -> Result<String, ApiError> {
    let memo = validate::memo(memo)?;
    if line_count == 0 || line_count > MAX_LINES {
        return invalid(&format!("each {what} needs 1 to {MAX_LINES} lines"));
    }
    Ok(memo)
}

/// Checks what every document (`what`) can be checked on without the store, whatever its lines
/// hold: the memo, 1 to 200 lines (`line_count`) and the due date of a credit document. Returns
/// the trimmed memo.
pub fn check_header(
    what: &str,
    memo: Option<&str>,
    date: NaiveDate,
    payment: &PaymentTerms,
    line_count: usize,
) -> Result<String, ApiError> {
    let memo = check_memo_and_lines(what, memo, line_count)?;
    if let PaymentTerms::Credit {
        due_date: Some(due),
    } = payment
        && *due < date
    {
        return invalid("payment.due_date must not be before the date");
    }
    Ok(memo)
}

/// Checks what a purchase or a sale (`what`) can be checked on without the store: the header
/// ([`check_header`]), positive quantities, unit prices that are not negative, and serial numbers
/// that are valid and, for one product, distinct across all lines. Returns the trimmed memo and
/// the lines.
pub fn check_document(
    what: &str,
    memo: Option<&str>,
    date: NaiveDate,
    payment: &PaymentTerms,
    lines: &[LineInput<'_>],
) -> Result<(String, Vec<CheckedLine>), ApiError> {
    let memo = check_header(what, memo, date, payment, lines.len())?;
    let mut seen = HashSet::new();
    let mut checked = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        if !line.quantity.is_positive() {
            return invalid("each line's quantity must be positive");
        }
        if line.unit_price < 0 {
            return invalid("unit_price must not be negative");
        }
        let serials = distinct_serials(&mut seen, line.product_id, line.serials)
            .map_err(|error| error.at_line(index))?;
        checked.push(CheckedLine {
            product_id: line.product_id,
            quantity: line.quantity,
            unit_price: line.unit_price,
            tax: line.tax,
            serials,
        });
    }
    Ok((memo, checked))
}

/// A line's serial numbers, trimmed and valid. `seen` holds the serials of the request's earlier
/// lines, so a serial that appears twice for one product, in one line or across lines, is a `422`.
pub fn distinct_serials(
    seen: &mut HashSet<(Uuid, String)>,
    product_id: Uuid,
    raw: Option<&[String]>,
) -> Result<Vec<String>, ApiError> {
    let mut serials = Vec::new();
    for raw in raw.into_iter().flatten() {
        let serial = validate::serial(raw)?;
        if !seen.insert((product_id, serial.clone())) {
            return invalid("a serial number is repeated");
        }
        serials.push(serial);
    }
    Ok(serials)
}

/// The document currency: a known ISO 4217 code, surrounding whitespace ignored.
pub fn parse_currency(code: &str) -> Result<Currency, ApiError> {
    Currency::parse(code.trim())
        .map_err(|_| ApiError::Validation("currency must be a known ISO 4217 code".into()))
}

/// Only an active product can be bought or sold.
pub fn check_active(product: &Product) -> Result<(), ApiError> {
    if product.active {
        Ok(())
    } else {
        invalid("each product must be active")
    }
}

/// The serial rules of a line of `quantity` with `serials`: other products take no serial
/// numbers; a serial-tracked product takes whole quantities and exactly one serial number per
/// unit.
pub fn check_serials(
    product: &Product,
    quantity: Quantity,
    serials: &[String],
) -> Result<(), ApiError> {
    if !product.serial_tracked {
        if !serials.is_empty() {
            return invalid("serials are only accepted for serial-tracked products");
        }
        return Ok(());
    }
    if !quantity.is_whole() {
        return invalid("serial-tracked products take whole quantities");
    }
    if serials.len() as i64 != quantity.milli() / UNIT_MILLI {
        return invalid("a serial-tracked line needs one serial number per unit");
    }
    Ok(())
}

/// The contact, if any, must exist and be active.
pub async fn check_contact(
    ctx: &mut PostingContext,
    contact_id: Option<Uuid>,
) -> Result<(), ApiError> {
    if let Some(id) = contact_id
        && !referenced(ctx.tx.contact(id).await, "contact_id")?.active
    {
        return invalid("contact_id must be an active contact");
    }
    Ok(())
}

/// The money account of a cash document, read from the store; `None` for credit.
pub async fn cash_account(
    ctx: &mut PostingContext,
    payment: &PaymentTerms,
) -> Result<Option<MoneyAccount>, ApiError> {
    match payment {
        PaymentTerms::Cash {
            money_account_id, ..
        } => Ok(Some(referenced(
            ctx.tx.money_account(*money_account_id).await,
            "payment.money_account_id",
        )?)),
        PaymentTerms::Credit { .. } => Ok(None),
    }
}

/// The due date of a credit document; a cash document has none.
pub fn due_date(payment: &PaymentTerms) -> Option<NaiveDate> {
    match payment {
        PaymentTerms::Credit { due_date } => *due_date,
        PaymentTerms::Cash { .. } => None,
    }
}

/// The sums of a document's lines: `total` in the document currency, and `tax_base` and
/// `total_base` in the base currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub total: i64,
    pub tax_base: i64,
    pub total_base: i64,
}

impl Totals {
    pub fn of(money: &[LineMoney]) -> Result<Totals, ApiError> {
        Ok(Totals {
            total: checked_sum(money.iter().map(|m| m.total))?,
            tax_base: checked_sum(money.iter().map(|m| m.tax_base))?,
            total_base: checked_sum(
                money
                    .iter()
                    .map(LineMoney::total_base)
                    .collect::<Result<Vec<_>, _>>()?,
            )?,
        })
    }
}

/// For a cash document, plans the full payment (`kind` payable) or collection (receivable) of
/// its own open item `item` from `account` and adds its lines to `entry`; `None` for credit.
///
/// `payment.amount` is in the account's currency: it defaults to the item's total when the
/// account is in the document currency and is required otherwise. `rate` is the document's
/// rate, used only when the account is in the document currency.
pub fn plan_full_settlement(
    entry: &mut EntryBuilder,
    base: Currency,
    kind: OpenItemKind,
    payment: &PaymentTerms,
    account: Option<&MoneyAccount>,
    rate: Option<ExchangeRate>,
    item: &OpenItem,
) -> Result<Option<PendingSettlement>, ApiError> {
    let (PaymentTerms::Cash { amount, .. }, Some(account)) = (payment, account) else {
        return Ok(None);
    };
    let same_currency = account.currency == item.currency;
    let amount = match amount {
        Some(amount) => *amount,
        None if same_currency => item.outstanding,
        None => {
            return invalid(
                "payment.amount is required when the money account is not in the document currency",
            );
        }
    };
    let settle_rate = if same_currency { rate } else { None };
    plan_settlement(
        entry,
        base,
        kind,
        account,
        amount,
        settle_rate,
        &[(item.clone(), item.outstanding)],
    )
    .map(Some)
}
