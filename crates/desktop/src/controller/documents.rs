//! Sales, purchases and expenses, and the returns and discounts against a sale or a purchase: the
//! forms, their live totals (computed with the same rule as the API, so the preview always equals
//! what gets recorded), the checks made before anything is sent, the API's answer shown on the
//! right field or line, the warnings of a posted operation and the list of the latest documents
//! of the screen.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use gridflow_api::error::MissingAtDate;
use gridflow_api::ops::discount::{DiscountLine, DiscountRequest};
use gridflow_api::ops::expense::{ExpenseLine, ExpenseRequest};
use gridflow_api::ops::purchase::{PurchaseLine, PurchaseRequest};
use gridflow_api::ops::returns::{CustomerReturnRequest, ReturnLine, SupplierReturnRequest};
use gridflow_api::ops::sale::{SaleLine, SaleRequest};
use gridflow_api::ops::{PaymentTerms, Warning};
use gridflow_api::routes::categories::CategoryDto;
use gridflow_api::routes::contacts::ContactDto;
use gridflow_api::routes::exchange_rates::SuggestedRateQuery;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::operations::{OperationDetailDto, OperationDto, OperationsQuery};
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_client::{ApiClient, ClientError, ErrorDetails};
use gridflow_core::{
    Currency, ExchangeRate, Money, Quantity, Sign, TaxLine, TaxTreatment, format_amount,
    format_percent_bp,
};
use gridflow_store::{ContactKind, OperationKind, OperationStatus, ProductKind};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem, VecModel};
use uuid::Uuid;

use super::catalogs::copy;
use super::operations::{CorrectionDraft, CorrectionForm};
use super::startup::FormErrors;
use super::{Controller, DoubtfulForm, FormName, Screen, UiError, parse_money, resolve_error};
use crate::help::HelpTopic;
use crate::prefs::Mode;
use crate::secrets::SecretStore;
use crate::{
    AppWindow, CreditErrors, CreditLine, Credits, DocumentErrors, DocumentLine, Documents,
    Messages, PostedWarning,
};

/// The most lines a document takes (the API's limit).
pub(super) const MAX_LINES: usize = 200;
/// The longest memo the API takes.
const MAX_MEMO_CHARS: usize = 500;
/// The longest line description the API takes.
const MAX_DESCRIPTION_CHARS: usize = 200;
/// The longest serial number the API takes.
const MAX_SERIAL_CHARS: usize = 64;
/// Thousandths in one unit of a quantity.
const UNIT_MILLI: i64 = 1_000;
/// How many of the latest documents the screen lists.
pub const RECENT_LIMIT: u32 = 20;
/// The most operations the API lists at once.
const PAGE_LIMIT: u32 = 500;
/// The `Messages.label-text` keys of the ways to pay, in the order of the payment drop-down.
const PAYMENT_KEYS: [&str; 2] = ["paid_now", "on_credit"];

/// What a document records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentKind {
    Sale,
    Purchase,
    Expense,
}

impl DocumentKind {
    /// The screen that records it.
    pub fn screen(self) -> Screen {
        match self {
            DocumentKind::Sale => Screen::Sales,
            DocumentKind::Purchase => Screen::Purchases,
            DocumentKind::Expense => Screen::Expenses,
        }
    }

    /// The document recorded on `screen`, if it records one.
    pub fn of(screen: Screen) -> Option<DocumentKind> {
        match screen {
            Screen::Sales => Some(DocumentKind::Sale),
            Screen::Purchases => Some(DocumentKind::Purchase),
            Screen::Expenses => Some(DocumentKind::Expense),
            _ => None,
        }
    }

    /// The operations this document creates.
    pub fn operation_kind(self) -> OperationKind {
        match self {
            DocumentKind::Sale => OperationKind::Sale,
            DocumentKind::Purchase => OperationKind::Purchase,
            DocumentKind::Expense => OperationKind::Expense,
        }
    }

    /// The sale or purchase an operation of `kind` is, if it is one.
    fn of_operation(kind: OperationKind) -> Option<DocumentKind> {
        match kind {
            OperationKind::Sale => Some(DocumentKind::Sale),
            OperationKind::Purchase => Some(DocumentKind::Purchase),
            _ => None,
        }
    }

    /// The returns against this document, for a sale or a purchase.
    fn return_kind(self) -> Option<OperationKind> {
        match self {
            DocumentKind::Sale => Some(OperationKind::CustomerReturn),
            DocumentKind::Purchase => Some(OperationKind::SupplierReturn),
            DocumentKind::Expense => None,
        }
    }

    /// Whether a line can take `product`: an active one on a sale or a purchase; a purchase
    /// never takes a service, and an expense takes no product.
    fn takes(self, product: &ProductDto) -> bool {
        product.active
            && match self {
                DocumentKind::Sale => true,
                DocumentKind::Purchase => product.kind != ProductKind::Service,
                DocumentKind::Expense => false,
            }
    }

    /// Whether the document can name `contact`: an active customer for a sale, an active
    /// supplier for a purchase or an expense.
    fn deals_with(self, contact: &ContactDto) -> bool {
        let kind = match self {
            DocumentKind::Sale => ContactKind::Customer,
            DocumentKind::Purchase | DocumentKind::Expense => ContactKind::Supplier,
        };
        contact.active && (contact.kind == kind || contact.kind == ContactKind::Both)
    }
}

/// The VAT of a line, as the user picks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaxChoice {
    /// A rate in basis points: 1600 is 16 %.
    Rate(u32),
    Exempt,
}

impl TaxChoice {
    /// What the API calls it.
    pub fn treatment(self) -> TaxTreatment {
        match self {
            TaxChoice::Rate(basis_points) => TaxTreatment::Rate { basis_points },
            TaxChoice::Exempt => TaxTreatment::Exempt,
        }
    }

    /// The choices a line offers: the business's rates (`SettingsDto::vat_rates_bp`) in their
    /// order, then exempt.
    pub fn choices(vat_rates_bp: &[u32]) -> Vec<TaxChoice> {
        vat_rates_bp
            .iter()
            .copied()
            .map(TaxChoice::Rate)
            .chain([TaxChoice::Exempt])
            .collect()
    }
}

/// How the document is settled, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaymentForm {
    /// Left owing; a blank due date means none.
    Credit { due_date: String },
    /// Paid now from a money account. The amount is in the account's currency and only read
    /// when that is not the document currency (an account in the base currency paying a
    /// foreign document), where it is required.
    Cash {
        money_account_id: Option<Uuid>,
        amount: String,
    },
}

/// A line as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineForm {
    pub product_id: Option<Uuid>,
    pub quantity: String,
    /// The price of one unit before tax, in the document currency.
    pub unit_price: String,
    pub tax: TaxChoice,
    /// One per unit of a serial-tracked product.
    pub serials: Vec<String>,
}

impl LineForm {
    /// An empty line with `tax`.
    pub fn blank(tax: TaxChoice) -> LineForm {
        LineForm {
            product_id: None,
            quantity: String::new(),
            unit_price: String::new(),
            tax,
            serials: Vec::new(),
        }
    }
}

/// A sale or purchase as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentForm {
    pub kind: DocumentKind,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub contact_id: Option<Uuid>,
    /// An ISO 4217 code, any case.
    pub currency: String,
    /// Base-currency units per unit of `currency`; only read for a foreign currency.
    pub rate: String,
    pub memo: String,
    pub payment: PaymentForm,
    pub lines: Vec<LineForm>,
}

/// The sums of a document, in minor units of its currency.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentTotals {
    pub subtotal: i64,
    pub tax: i64,
    pub total: i64,
}

impl DocumentTotals {
    /// These sums with a line of `subtotal` and `tax` added, split with
    /// [`TaxLine::from_subtotal`] exactly as the API does; `None` when it overflows.
    fn plus(self, subtotal: i64, currency: Currency, tax: TaxTreatment) -> Option<DocumentTotals> {
        let split = TaxLine::from_subtotal(Money::new(subtotal, currency), tax).ok()?;
        Some(DocumentTotals {
            subtotal: self.subtotal.checked_add(split.subtotal.minor)?,
            tax: self.tax.checked_add(split.tax.minor)?,
            total: self.total.checked_add(split.total.minor)?,
        })
    }
}

/// The header fields shared by a sale, a purchase and an expense, as typed.
pub(super) struct HeaderText<'a> {
    pub(super) date: &'a str,
    pub(super) currency: &'a str,
    pub(super) rate: &'a str,
    pub(super) memo: &'a str,
    pub(super) payment: &'a PaymentForm,
}

/// A header that passed the checks.
pub(super) struct CheckedHeader {
    pub(super) date: NaiveDate,
    pub(super) currency: Currency,
    pub(super) rate: Option<String>,
    pub(super) memo: Option<String>,
    pub(super) payment: PaymentTerms,
}

/// A line that passed the checks.
struct CheckedLine {
    product_id: Uuid,
    quantity: Quantity,
    unit_price: i64,
    tax: TaxTreatment,
    serials: Option<Vec<String>>,
}

/// A document that passed the checks.
struct Checked {
    header: CheckedHeader,
    lines: Vec<CheckedLine>,
}

pub(super) fn line_key(index: usize, field: &str) -> String {
    list_key("lines", index, field)
}

/// The key of a field of line `index` of the form's `list`.
pub(super) fn list_key(list: &str, index: usize, field: &str) -> String {
    format!("{list}[{index}].{field}")
}

/// A date typed as `YYYY-MM-DD`; blank is `None` (and `required` when `required` is set).
pub(super) fn date_field(
    errors: &mut FormErrors,
    field: &'static str,
    text: &str,
    required: bool,
) -> Option<NaiveDate> {
    let text = text.trim();
    if text.is_empty() {
        if required {
            errors.add(field, "required");
        }
        return None;
    }
    match NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        Ok(date) => Some(date),
        Err(_) => {
            errors.add(field, "invalid_date");
            None
        }
    }
}

/// The currency typed in `text`, or its error under `currency`.
fn currency_field(errors: &mut FormErrors, text: &str) -> Option<Currency> {
    let code = text.trim().to_uppercase();
    if code.is_empty() {
        errors.add("currency", "required");
        return None;
    }
    match Currency::parse(&code) {
        Ok(currency) => Some(currency),
        Err(_) => {
            errors.add("currency", "invalid_currency");
            None
        }
    }
}

/// The memo, trimmed; `None` when blank.
pub(super) fn memo_field(errors: &mut FormErrors, text: &str) -> Option<String> {
    single_line_field(errors, "memo", text)
}

/// An optional text under the rules of a memo (one line, up to 500 characters), trimmed; `None`
/// when blank. Its errors go under `field`.
pub(super) fn single_line_field(
    errors: &mut FormErrors,
    field: &'static str,
    text: &str,
) -> Option<String> {
    let text = text.trim();
    if text.chars().count() > MAX_MEMO_CHARS {
        errors.add(field, "memo_too_long");
    } else if text.chars().any(char::is_control) {
        errors.add(field, "invalid_characters");
    }
    (!text.is_empty()).then(|| text.to_owned())
}

/// A line's description, trimmed and required, under `key`.
pub(super) fn description_field(
    errors: &mut FormErrors,
    key: String,
    text: &str,
) -> Option<String> {
    let description = text.trim();
    if description.is_empty() {
        errors.add(key, "required");
        None
    } else if description.chars().count() > MAX_DESCRIPTION_CHARS {
        errors.add(key, "name_too_long");
        None
    } else if description.chars().any(char::is_control) {
        errors.add(key, "invalid_characters");
        None
    } else {
        Some(description.to_owned())
    }
}

pub(super) fn line_count(errors: &mut FormErrors, count: usize) {
    if count == 0 {
        errors.add("lines", "no_lines");
    } else if count > MAX_LINES {
        errors.add("lines", "too_many_lines");
    }
}

/// How the document is settled. A cash amount is read in the money account's currency, and is
/// required when that is not the document currency; an account in neither the document
/// currency nor the base currency `base` is refused.
fn payment_terms(
    errors: &mut FormErrors,
    payment: &PaymentForm,
    date: Option<NaiveDate>,
    currency: Option<Currency>,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Option<PaymentTerms> {
    match payment {
        PaymentForm::Credit { due_date } => {
            let due = date_field(errors, "payment.due_date", due_date, false);
            if let (Some(due), Some(date)) = (due, date)
                && due < date
            {
                errors.add("payment.due_date", "due_before_date");
            }
            Some(PaymentTerms::Credit { due_date: due })
        }
        PaymentForm::Cash {
            money_account_id,
            amount,
        } => {
            if money_account_id.is_none() {
                errors.add("payment.money_account_id", "required");
            }
            let account = money_account_id
                .and_then(|id| accounts.iter().find(|account| account.id == id))
                .map(|account| account.currency);
            let mut read = |currency: Currency| {
                parse_money(amount, currency, Sign::Positive)
                    .map_err(|code| errors.add("payment.amount", code))
                    .ok()
            };
            let amount = match (account, currency) {
                (Some(account), Some(document)) if account != document => {
                    if account == base {
                        read(account)
                    } else {
                        errors.add("payment.money_account_id", "account_currency");
                        None
                    }
                }
                (Some(_), _) => None,
                // An account the app does not know: the API decides.
                (None, _) if amount.trim().is_empty() => None,
                (None, Some(document)) if document == base => read(document),
                (None, _) => read(base),
            };
            Some(PaymentTerms::Cash {
                money_account_id: (*money_account_id)?,
                amount,
            })
        }
    }
}

/// Checks the header; gives the currency apart, as the lines need it even when another header
/// field is wrong.
pub(super) fn check_header(
    errors: &mut FormErrors,
    header: &HeaderText<'_>,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> (Option<Currency>, Option<CheckedHeader>) {
    let date = date_field(errors, "date", header.date, true);
    let currency = currency_field(errors, header.currency);
    let rate = match currency {
        Some(currency) if currency != base => {
            let text = header.rate.trim();
            if text.is_empty() {
                errors.add("rate", "required");
            } else if ExchangeRate::parse(text).is_err() {
                errors.add("rate", "invalid_rate");
            }
            Some(text.to_owned())
        }
        _ => None,
    };
    let memo = memo_field(errors, header.memo);
    let payment = payment_terms(errors, header.payment, date, currency, base, accounts);
    let checked = match (date, currency, payment) {
        (Some(date), Some(currency), Some(payment)) => Some(CheckedHeader {
            date,
            currency,
            rate,
            memo,
            payment,
        }),
        _ => None,
    };
    (currency, checked)
}

/// A quantity typed as plain digits with up to 3 decimals, greater than zero.
pub(super) fn parse_quantity(text: &str) -> Result<Quantity, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("required");
    }
    let quantity = Quantity::parse(text).map_err(|_| "invalid_quantity")?;
    if quantity.is_positive() {
        Ok(quantity)
    } else {
        Err("zero")
    }
}

/// The serial numbers of a line, trimmed, blanks left out.
pub(super) fn clean_serials(serials: &[String]) -> Vec<String> {
    serials
        .iter()
        .map(|serial| serial.trim())
        .filter(|serial| !serial.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Splits what the user typed in a line's serial numbers field: one per line or separated by
/// commas.
pub fn split_serials(text: &str) -> Vec<String> {
    clean_serials(
        &text
            .split([',', '\n', ';'])
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    )
}

/// The serial number rules of line `index` of `product_id`: a product not tracked by serial
/// number takes none; a tracked one takes whole quantities and exactly one serial number per
/// unit, never repeated for the same product (`seen`).
pub(super) fn check_serials(
    errors: &mut FormErrors,
    index: usize,
    product_id: Uuid,
    serial_tracked: bool,
    quantity: &str,
    serials: &[String],
    seen: &mut HashSet<(Uuid, String)>,
) {
    let serials = clean_serials(serials);
    if serials
        .iter()
        .any(|serial| serial.chars().count() > MAX_SERIAL_CHARS)
    {
        errors.add(line_key(index, "serials"), "serial_too_long");
    }
    if !serial_tracked {
        if !serials.is_empty() {
            errors.add(line_key(index, "serials"), "no_serials");
        }
        return;
    }
    let Ok(quantity) = parse_quantity(quantity) else {
        return;
    };
    if !quantity.is_whole() {
        errors.add(line_key(index, "quantity"), "whole_quantity");
        return;
    }
    if i64::try_from(serials.len()).ok() != Some(quantity.milli() / UNIT_MILLI) {
        errors.add(line_key(index, "serials"), "serial_count");
    }
    for serial in serials {
        if !seen.insert((product_id, serial)) {
            errors.add(line_key(index, "serials"), "serial_repeated");
        }
    }
}

/// The VAT choice of a recorded line.
pub(super) fn tax_choice(treatment: TaxTreatment) -> TaxChoice {
    match treatment {
        TaxTreatment::Rate { basis_points } => TaxChoice::Rate(basis_points),
        TaxTreatment::Exempt => TaxChoice::Exempt,
    }
}

/// A recorded rate (`"17.250000"`, six decimals) as the user types it (`"17.25"`); blank for
/// none.
pub(super) fn rate_text(rate: Option<&str>) -> String {
    let rate = rate.unwrap_or_default();
    if rate.contains('.') {
        rate.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        rate.to_owned()
    }
}

/// `minor` units of `currency` as the user types them, without the sign.
pub(super) fn amount_text(minor: i64, currency: Currency) -> String {
    format_amount(minor.saturating_abs(), currency)
}

/// How the recorded document `detail` was settled, as typed: paid now from the account its
/// money moved through (the amount only when that account is not in the document currency, as
/// the form asks), or on credit until `due_date`, the due date of its open item.
pub(super) fn payment_of(
    detail: &OperationDetailDto,
    due_date: Option<NaiveDate>,
    accounts: &[MoneyAccountDto],
) -> PaymentForm {
    match detail.movements.first() {
        Some(movement) => {
            let account = accounts
                .iter()
                .find(|account| account.id == movement.money_account_id)
                .map(|account| account.currency);
            let amount = match account {
                Some(currency) if currency.code() != detail.header.currency => {
                    amount_text(movement.amount, currency)
                }
                _ => String::new(),
            };
            PaymentForm::Cash {
                money_account_id: Some(movement.money_account_id),
                amount,
            }
        }
        None => PaymentForm::Credit {
            due_date: due_date.map(|due| due.to_string()).unwrap_or_default(),
        },
    }
}

impl DocumentForm {
    /// The sale or purchase `detail` recorded (`None` for any other operation), as a form dated
    /// `date`, ready to record again (§7.7 "Corregir"): its contact, currency and rate, memo,
    /// payment ([`payment_of`]) and lines. The serial numbers of a line are not part of the
    /// recorded detail, so a serial-tracked line asks for them again.
    pub fn from_operation(
        detail: &OperationDetailDto,
        due_date: Option<NaiveDate>,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<DocumentForm> {
        let kind = DocumentKind::of_operation(detail.header.kind)?;
        let currency = Currency::parse(&detail.header.currency).ok()?;
        Some(DocumentForm {
            kind,
            date: date.to_owned(),
            contact_id: detail.header.contact_id,
            currency: currency.code().to_owned(),
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
            payment: payment_of(detail, due_date, accounts),
            lines: detail
                .lines
                .iter()
                .map(|line| LineForm {
                    product_id: line.product_id,
                    quantity: line.quantity.map(|q| q.to_string()).unwrap_or_default(),
                    unit_price: line
                        .unit_price
                        .map(|price| amount_text(price, currency))
                        .unwrap_or_default(),
                    tax: tax_choice(line.treatment),
                    serials: Vec::new(),
                })
                .collect(),
        })
    }

    fn header(&self) -> HeaderText<'_> {
        HeaderText {
            date: &self.date,
            currency: &self.currency,
            rate: &self.rate,
            memo: &self.memo,
            payment: &self.payment,
        }
    }

    /// The quantity, unit price and subtotal of line `index`, or its errors. The price is only
    /// read when the currency is known.
    fn line_amounts(
        &self,
        errors: &mut FormErrors,
        index: usize,
        currency: Option<Currency>,
    ) -> Option<(Quantity, i64, i64)> {
        let line = &self.lines[index];
        let quantity = parse_quantity(&line.quantity)
            .map_err(|code| errors.add(line_key(index, "quantity"), code))
            .ok();
        let currency = currency?;
        let price = parse_money(&line.unit_price, currency, Sign::Positive)
            .map_err(|code| errors.add(line_key(index, "unit_price"), code))
            .ok();
        let (quantity, price) = (quantity?, price?);
        match quantity.times_price(price) {
            Ok(subtotal) if subtotal > 0 => Some((quantity, price, subtotal)),
            Ok(_) => {
                errors.add(line_key(index, "unit_price"), "zero");
                None
            }
            Err(_) => {
                errors.add(line_key(index, "unit_price"), "too_large");
                None
            }
        }
    }

    /// The live preview: subtotal, tax and total, each line split with
    /// [`TaxLine::from_subtotal`] exactly as the API does, then added up. Only the currency, the
    /// quantities and the prices are read.
    pub fn totals(&self) -> Result<DocumentTotals, FormErrors> {
        let mut errors = FormErrors::default();
        let currency = currency_field(&mut errors, &self.currency);
        line_count(&mut errors, self.lines.len());
        let mut totals = DocumentTotals::default();
        for (index, line) in self.lines.iter().enumerate() {
            let Some((_, _, subtotal)) = self.line_amounts(&mut errors, index, currency) else {
                continue;
            };
            let Some(currency) = currency else {
                continue;
            };
            match totals.plus(subtotal, currency, line.tax.treatment()) {
                Some(sum) => totals = sum,
                None => errors.add(line_key(index, "unit_price"), "too_large"),
            }
        }
        if errors.is_empty() {
            Ok(totals)
        } else {
            Err(errors)
        }
    }

    /// Every check that needs no stored data, in the base currency `base`; `accounts` give the
    /// currency of a cash payment's money account.
    fn check(&self, base: Currency, accounts: &[MoneyAccountDto]) -> Result<Checked, FormErrors> {
        let mut errors = FormErrors::default();
        let (currency, header) = check_header(&mut errors, &self.header(), base, accounts);
        line_count(&mut errors, self.lines.len());
        let mut lines = Vec::with_capacity(self.lines.len());
        for (index, line) in self.lines.iter().enumerate() {
            if line.product_id.is_none() {
                errors.add(line_key(index, "product_id"), "required");
            }
            let amounts = self.line_amounts(&mut errors, index, currency);
            if let (Some(product_id), Some((quantity, unit_price, _))) = (line.product_id, amounts)
            {
                let serials = clean_serials(&line.serials);
                lines.push(CheckedLine {
                    product_id,
                    quantity,
                    unit_price,
                    tax: line.tax.treatment(),
                    serials: (!serials.is_empty()).then_some(serials),
                });
            }
        }
        match header {
            Some(header) if errors.is_empty() => Ok(Checked { header, lines }),
            _ => Err(errors),
        }
    }

    /// The sale request, or the fields to fix. Amounts are read in the document currency; the
    /// rate is required for a foreign currency and left out for the base currency `base`; a cash
    /// amount is read in the currency of its account, found in `accounts`.
    pub fn to_sale(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<SaleRequest, FormErrors> {
        let Checked { header, lines } = self.check(base, accounts)?;
        Ok(SaleRequest {
            date: header.date,
            contact_id: self.contact_id,
            currency: header.currency.code().to_owned(),
            rate: header.rate,
            memo: header.memo,
            payment: header.payment,
            lines: lines
                .into_iter()
                .map(|line| SaleLine {
                    product_id: line.product_id,
                    quantity: line.quantity,
                    unit_price: line.unit_price,
                    tax: line.tax,
                    serials: line.serials,
                })
                .collect(),
        })
    }

    /// The purchase request, or the fields to fix, read like [`DocumentForm::to_sale`].
    pub fn to_purchase(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<PurchaseRequest, FormErrors> {
        let Checked { header, lines } = self.check(base, accounts)?;
        Ok(PurchaseRequest {
            date: header.date,
            contact_id: self.contact_id,
            currency: header.currency.code().to_owned(),
            rate: header.rate,
            memo: header.memo,
            payment: header.payment,
            lines: lines
                .into_iter()
                .map(|line| PurchaseLine {
                    product_id: line.product_id,
                    quantity: line.quantity,
                    unit_price: line.unit_price,
                    tax: line.tax,
                    serials: line.serials,
                })
                .collect(),
        })
    }

    /// The serial number rules of each line against its product (see [`check_serials`]).
    pub fn check_products(&self, products: &[ProductDto]) -> FormErrors {
        let mut errors = FormErrors::default();
        let mut seen = HashSet::new();
        for (index, line) in self.lines.iter().enumerate() {
            let Some(product) = line
                .product_id
                .and_then(|id| products.iter().find(|product| product.id == id))
            else {
                continue;
            };
            check_serials(
                &mut errors,
                index,
                product.id,
                product.serial_tracked,
                &line.quantity,
                &line.serials,
                &mut seen,
            );
        }
        errors
    }
}

/// An expense line as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseLineForm {
    /// A category of an expense level; ISR paid goes to one of the `income_tax` level.
    pub category_id: Option<Uuid>,
    pub description: String,
    /// The amount before tax, in the document currency.
    pub subtotal: String,
    pub tax: TaxChoice,
}

impl ExpenseLineForm {
    /// An empty line with `tax`.
    pub fn blank(tax: TaxChoice) -> ExpenseLineForm {
        ExpenseLineForm {
            category_id: None,
            description: String::new(),
            subtotal: String::new(),
            tax,
        }
    }
}

/// An expense as typed: the header of a purchase, and lines of a category and an amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseForm {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub contact_id: Option<Uuid>,
    pub currency: String,
    pub rate: String,
    pub memo: String,
    pub payment: PaymentForm,
    pub lines: Vec<ExpenseLineForm>,
}

/// The categories an expense line can take: the active ones of an expense level (cost of sales,
/// operating expenses, other expenses and income tax), in the catalog's order.
pub fn expense_categories(categories: &[CategoryDto]) -> Vec<&CategoryDto> {
    categories
        .iter()
        .filter(|category| category.active && category.level.is_expense())
        .collect()
}

impl ExpenseForm {
    /// The expense `detail` recorded (`None` for any other operation), as a form dated `date`,
    /// like [`DocumentForm::from_operation`].
    pub fn from_operation(
        detail: &OperationDetailDto,
        due_date: Option<NaiveDate>,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<ExpenseForm> {
        if detail.header.kind != OperationKind::Expense {
            return None;
        }
        let currency = Currency::parse(&detail.header.currency).ok()?;
        Some(ExpenseForm {
            date: date.to_owned(),
            contact_id: detail.header.contact_id,
            currency: currency.code().to_owned(),
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
            payment: payment_of(detail, due_date, accounts),
            lines: detail
                .lines
                .iter()
                .map(|line| ExpenseLineForm {
                    category_id: line.category_id,
                    description: line.description.clone(),
                    subtotal: amount_text(line.subtotal, currency),
                    tax: tax_choice(line.treatment),
                })
                .collect(),
        })
    }

    fn header(&self) -> HeaderText<'_> {
        HeaderText {
            date: &self.date,
            currency: &self.currency,
            rate: &self.rate,
            memo: &self.memo,
            payment: &self.payment,
        }
    }

    fn line_subtotal(
        &self,
        errors: &mut FormErrors,
        index: usize,
        currency: Option<Currency>,
    ) -> Option<i64> {
        parse_money(&self.lines[index].subtotal, currency?, Sign::Positive)
            .map_err(|code| errors.add(line_key(index, "subtotal"), code))
            .ok()
    }

    /// The live preview, added up like [`DocumentForm::totals`].
    pub fn totals(&self) -> Result<DocumentTotals, FormErrors> {
        let mut errors = FormErrors::default();
        let currency = currency_field(&mut errors, &self.currency);
        line_count(&mut errors, self.lines.len());
        let mut totals = DocumentTotals::default();
        for (index, line) in self.lines.iter().enumerate() {
            let (Some(subtotal), Some(currency)) =
                (self.line_subtotal(&mut errors, index, currency), currency)
            else {
                continue;
            };
            match totals.plus(subtotal, currency, line.tax.treatment()) {
                Some(sum) => totals = sum,
                None => errors.add(line_key(index, "subtotal"), "too_large"),
            }
        }
        if errors.is_empty() {
            Ok(totals)
        } else {
            Err(errors)
        }
    }

    /// The expense request, or the fields to fix, read like [`DocumentForm::to_sale`]; each line
    /// needs a category and a description.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<ExpenseRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let (currency, header) = check_header(&mut errors, &self.header(), base, accounts);
        line_count(&mut errors, self.lines.len());
        let mut lines = Vec::with_capacity(self.lines.len());
        for (index, line) in self.lines.iter().enumerate() {
            if line.category_id.is_none() {
                errors.add(line_key(index, "category_id"), "required");
            }
            let description = description_field(
                &mut errors,
                line_key(index, "description"),
                &line.description,
            );
            let subtotal = self.line_subtotal(&mut errors, index, currency);
            if let (Some(category_id), Some(description), Some(subtotal)) =
                (line.category_id, description, subtotal)
            {
                lines.push(ExpenseLine {
                    category_id,
                    description,
                    subtotal,
                    tax: line.tax.treatment(),
                });
            }
        }
        match header {
            Some(header) if errors.is_empty() => Ok(ExpenseRequest {
                date: header.date,
                contact_id: self.contact_id,
                currency: header.currency.code().to_owned(),
                rate: header.rate,
                memo: header.memo,
                payment: header.payment,
                lines,
            }),
            _ => Err(errors),
        }
    }
}

/// A line of a return, prefilled from a product line of the sale or purchase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnLineForm {
    /// The `line_no` of the source line.
    pub source_line_no: i32,
    pub product_id: Uuid,
    /// The source line's description: the product's name when it was recorded.
    pub description: String,
    pub serial_tracked: bool,
    /// What the source line holds.
    pub sold: Quantity,
    /// What the source line holds minus what active returns already took back.
    pub returnable: Quantity,
    /// As typed; prefilled with `returnable`, blank leaves the line out.
    pub quantity: String,
    pub serials: Vec<String>,
}

/// A customer return (against a sale) or a return to a supplier (against a purchase).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnForm {
    /// The sale or purchase the goods come back from.
    pub source_kind: DocumentKind,
    pub source_operation_id: Uuid,
    pub source_date: NaiveDate,
    pub source_contact_id: Option<Uuid>,
    /// The source's currency, which the return is in.
    pub currency: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// Where a refund is paid from or into, when the return is worth more than is still owed.
    pub refund_account_id: Option<Uuid>,
    pub memo: String,
    /// Only the source's lines that can still come back.
    pub lines: Vec<ReturnLineForm>,
}

/// A line of a discount, prefilled from a line of the sale or purchase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscountLineForm {
    pub source_line_no: i32,
    pub description: String,
    /// The source line's subtotal, in minor units of its currency.
    pub source_subtotal: i64,
    /// The discount before tax, as typed; blank leaves the line out.
    pub subtotal: String,
}

/// A discount (credit note) on a sale or a purchase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscountForm {
    pub source_kind: DocumentKind,
    pub source_operation_id: Uuid,
    pub source_date: NaiveDate,
    pub source_contact_id: Option<Uuid>,
    pub currency: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub refund_account_id: Option<Uuid>,
    pub memo: String,
    pub lines: Vec<DiscountLineForm>,
}

/// The header of a return or a discount, or its errors.
fn credit_header(
    errors: &mut FormErrors,
    date: &str,
    memo: &str,
) -> (Option<NaiveDate>, Option<String>) {
    let date = date_field(errors, "date", date, true);
    let memo = memo_field(errors, memo);
    (date, memo)
}

impl ReturnForm {
    /// The return of `detail` (a sale or a purchase; `None` for anything else) dated `date`:
    /// only its product lines with something left to return, after the quantities `returned`
    /// by its active returns, keyed by source line number. Each quantity starts at what can
    /// still come back.
    pub fn prefill(
        detail: &OperationDetailDto,
        returned: &HashMap<i32, Quantity>,
        products: &[ProductDto],
        date: &str,
    ) -> Option<ReturnForm> {
        let source_kind = DocumentKind::of_operation(detail.header.kind)?;
        let lines = detail
            .lines
            .iter()
            .filter_map(|line| {
                let (product_id, sold) = (line.product_id?, line.quantity?);
                let taken = returned
                    .get(&line.line_no)
                    .copied()
                    .unwrap_or(Quantity::ZERO);
                let returnable = sold
                    .checked_sub(taken)
                    .ok()
                    .filter(|left| left.is_positive())?;
                Some(ReturnLineForm {
                    source_line_no: line.line_no,
                    product_id,
                    description: line.description.clone(),
                    serial_tracked: products
                        .iter()
                        .any(|product| product.id == product_id && product.serial_tracked),
                    sold,
                    returnable,
                    quantity: returnable.to_string(),
                    serials: Vec::new(),
                })
            })
            .collect();
        Some(ReturnForm {
            source_kind,
            source_operation_id: detail.header.id,
            source_date: detail.header.date,
            source_contact_id: detail.header.contact_id,
            currency: detail.header.currency.clone(),
            date: date.to_owned(),
            refund_account_id: None,
            memo: String::new(),
            lines,
        })
    }

    /// The date, the memo and the lines with a quantity, or the fields to fix: a quantity is at
    /// most what can still come back, and the serial number rules hold.
    fn check(&self) -> Result<(NaiveDate, Option<String>, Vec<ReturnLine>), FormErrors> {
        let mut errors = FormErrors::default();
        let (date, memo) = credit_header(&mut errors, &self.date, &self.memo);
        let mut seen = HashSet::new();
        let mut lines = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            if line.is_blank() {
                continue;
            }
            let quantity = match parse_quantity(&line.quantity) {
                Ok(quantity) if quantity > line.returnable => {
                    errors.add(line_key(index, "quantity"), "exceeds_returnable");
                    None
                }
                Ok(quantity) => Some(quantity),
                Err(code) => {
                    errors.add(line_key(index, "quantity"), code);
                    None
                }
            };
            check_serials(
                &mut errors,
                index,
                line.product_id,
                line.serial_tracked,
                &line.quantity,
                &line.serials,
                &mut seen,
            );
            if let Some(quantity) = quantity {
                let serials = clean_serials(&line.serials);
                lines.push(ReturnLine {
                    source_line_no: line.source_line_no,
                    quantity,
                    serials: (!serials.is_empty()).then_some(serials),
                });
            }
        }
        if lines.is_empty() && !errors.0.keys().any(|key| key.starts_with("lines[")) {
            errors.add("lines", "nothing_entered");
        }
        match date {
            Some(date) if errors.is_empty() => Ok((date, memo, lines)),
            _ => Err(errors),
        }
    }

    /// The customer return of a sale, or the fields to fix.
    pub fn to_customer_return(&self) -> Result<CustomerReturnRequest, FormErrors> {
        let (date, memo, lines) = self.check()?;
        Ok(CustomerReturnRequest {
            date,
            sale_id: self.source_operation_id,
            refund_account_id: self.refund_account_id,
            memo,
            lines,
        })
    }

    /// The return to the supplier of a purchase, or the fields to fix.
    pub fn to_supplier_return(&self) -> Result<SupplierReturnRequest, FormErrors> {
        let (date, memo, lines) = self.check()?;
        Ok(SupplierReturnRequest {
            date,
            purchase_id: self.source_operation_id,
            refund_account_id: self.refund_account_id,
            memo,
            lines,
        })
    }
}

impl ReturnLineForm {
    /// A line without a quantity does not come back: it is left out of the request.
    fn is_blank(&self) -> bool {
        self.quantity.trim().is_empty()
    }
}

impl DiscountForm {
    /// The discount on `detail` (a sale or a purchase; `None` for anything else) dated `date`,
    /// with every line of it and no amount yet.
    pub fn prefill(detail: &OperationDetailDto, date: &str) -> Option<DiscountForm> {
        let source_kind = DocumentKind::of_operation(detail.header.kind)?;
        Some(DiscountForm {
            source_kind,
            source_operation_id: detail.header.id,
            source_date: detail.header.date,
            source_contact_id: detail.header.contact_id,
            currency: detail.header.currency.clone(),
            date: date.to_owned(),
            refund_account_id: None,
            memo: String::new(),
            lines: detail
                .lines
                .iter()
                .map(|line| DiscountLineForm {
                    source_line_no: line.line_no,
                    description: line.description.clone(),
                    source_subtotal: line.subtotal,
                    subtotal: String::new(),
                })
                .collect(),
        })
    }

    /// The discount request, or the fields to fix; amounts are read in the source's currency.
    pub fn to_request(&self) -> Result<DiscountRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let (date, memo) = credit_header(&mut errors, &self.date, &self.memo);
        let currency = Currency::parse(&self.currency).ok();
        let mut lines = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            if line.subtotal.trim().is_empty() {
                continue;
            }
            let Some(currency) = currency else {
                errors.add(line_key(index, "subtotal"), "invalid_currency");
                continue;
            };
            match parse_money(&line.subtotal, currency, Sign::Positive) {
                Ok(subtotal) => lines.push(DiscountLine {
                    source_line_no: line.source_line_no,
                    subtotal,
                }),
                Err(code) => errors.add(line_key(index, "subtotal"), code),
            }
        }
        if lines.is_empty() && !errors.0.keys().any(|key| key.starts_with("lines[")) {
            errors.add("lines", "nothing_entered");
        }
        match date {
            Some(date) if errors.is_empty() => Ok(DiscountRequest {
                date,
                operation_id: self.source_operation_id,
                refund_account_id: self.refund_account_id,
                memo,
                lines,
            }),
            _ => Err(errors),
        }
    }
}

/// An operation the API recorded.
#[derive(Debug)]
pub struct PostedDocument {
    pub operation_id: Uuid,
    /// The API's own sums of the recorded lines.
    pub totals: DocumentTotals,
    pub warnings: Vec<Warning>,
}

impl From<PostedOperationResponse> for PostedDocument {
    fn from(response: PostedOperationResponse) -> PostedDocument {
        let lines = &response.operation.lines;
        PostedDocument {
            operation_id: response.operation.header.id,
            totals: DocumentTotals {
                subtotal: lines.iter().map(|line| line.subtotal).sum(),
                tax: lines.iter().map(|line| line.tax).sum(),
                total: lines.iter().map(|line| line.total).sum(),
            },
            warnings: response.warnings,
        }
    }
}

/// Why a document was not recorded.
#[derive(Debug)]
pub enum PostError {
    /// Fields or lines to fix, keyed like [`FormErrors`]. A form the app finds wrong sends no
    /// request; a refusal of the API (`409`, `422`) comes back here too, under `form` with its
    /// message under `form_detail` and, when a help text explains it, its topic under
    /// `form_help`; and on the line or field it names when it names one.
    Invalid(FormErrors),
    /// Any other failure; show it through [`super::handle_error`].
    Failed(ClientError),
}

/// Whether the operation of a request that failed with `error` may be recorded all the same: the
/// server did not say. A certificate that is not trusted ([`ClientError::Tls`]) ends the
/// connection before the request is sent.
pub fn may_be_recorded(error: &ClientError) -> bool {
    match error {
        ClientError::Timeout | ClientError::Network(_) | ClientError::Decode(_) => true,
        ClientError::Api { status, .. } => *status >= 500,
        _ => false,
    }
}

/// The idempotency key of a form: the server records an operation once per key, so sending the
/// same form again after a lost answer never records it twice.
///
/// The only rule, for every form: an empty form starts with a new key ([`DraftKey::renew`]), and
/// so does a corrected operation put on it. The key stays with the form through refusals,
/// timeouts and edits, wherever the form goes, until the operation is recorded or the form is
/// cleared, which both leave an empty form. A cancellation has no form: its key stays with the
/// operation being cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftKey(Uuid);

impl DraftKey {
    pub fn new() -> DraftKey {
        DraftKey(Uuid::now_v7())
    }

    /// The form was emptied, or something else was put on it: it is another operation.
    pub fn renew(&mut self) {
        *self = DraftKey::new();
    }

    /// The key as the API takes it.
    pub fn uuid(self) -> Uuid {
        self.0
    }
}

impl Default for DraftKey {
    fn default() -> DraftKey {
        DraftKey::new()
    }
}

/// What a form shows when its operation was not recorded or may not be: the errors to put on it,
/// or a failure for [`Controller::fail`]. Every form that records goes through here, so that all
/// of them say the same when the server did not answer. Run it in the background work, like
/// [`resolve_error`].
pub(super) fn not_recorded(
    error: PostError,
    used_token: Option<&str>,
    secrets: &dyn SecretStore,
    mode: &Mode,
) -> Result<UiError, FormErrors> {
    match error {
        PostError::Invalid(errors) => Err(errors),
        PostError::Failed(error) if may_be_recorded(&error) => {
            tracing::warn!(%error, "the server did not say whether it recorded the operation");
            let mut errors = FormErrors::default();
            errors.add("form", "unconfirmed");
            Err(errors)
        }
        PostError::Failed(error) => Ok(resolve_error(&error, used_token, secrets, mode)),
    }
}

/// The key of a form and what is known of the operation sent with it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FormKey {
    key: DraftKey,
    /// It is being sent.
    sending: bool,
    /// It is or may be recorded: the `Messages.error-text` code that says so, which stays on the
    /// form until the server settles it.
    doubt: Option<&'static str>,
}

impl FormKey {
    /// See [`DraftKey::renew`]: nothing was sent with the new key.
    pub(super) fn renew(&mut self) {
        *self = FormKey::default();
    }

    /// The form is sent now, with the key this gives.
    pub(super) fn send(&mut self) -> DraftKey {
        self.sending = true;
        self.key
    }

    /// Whether the form is still the one sent with `key`.
    pub(super) fn is(&self, key: DraftKey) -> bool {
        self.key == key
    }

    /// Whether the operation is or may be recorded, also while it is being sent. The form then
    /// keeps what recording changes on the server (the items a collection settled, the asset a
    /// disposal took away) as it was, so that it can be sent again.
    pub(super) fn unsettled(&self) -> bool {
        self.sending || self.doubt.is_some()
    }

    /// Whether nobody knows if the operation was recorded: with another key it could be recorded
    /// twice.
    pub(super) fn unanswered(&self) -> bool {
        self.sending || self.doubt == Some("unconfirmed")
    }

    /// The session ended: an answer still on its way will not be read. Gives the errors to show
    /// when the form was being sent.
    pub(super) fn interrupted(&mut self) -> Option<FormErrors> {
        if !std::mem::take(&mut self.sending) {
            return None;
        }
        self.doubt.get_or_insert("unconfirmed");
        Some(self.mark(FormErrors::default()))
    }

    /// The form was not recorded, or may not be: gives the errors to show, [marked](Self::mark).
    pub(super) fn refused(&mut self, mut errors: FormErrors) -> FormErrors {
        self.sending = false;
        match errors.get("form") {
            Some("unconfirmed") => self.doubt = Some("unconfirmed"),
            Some("idempotency_key_reused") => self.doubt = Some("idempotency_key_reused"),
            // The server refuses what it cannot read before it looks at the key, so this says
            // nothing about an earlier try.
            Some("validation_error") if self.doubt == Some("unconfirmed") => {
                errors
                    .0
                    .insert("form".to_owned(), "unconfirmed_refused".to_owned());
            }
            // The server refused it, which leaves the key free: nothing was recorded with it.
            Some(_) => self.doubt = None,
            // The app found the errors itself and sent nothing.
            None => {}
        }
        self.mark(errors)
    }

    /// The server did not take the form, such as when it is busy, which says nothing about an
    /// earlier try: gives the errors to show.
    pub(super) fn failed(&mut self) -> FormErrors {
        self.sending = false;
        self.mark(FormErrors::default())
    }

    /// `errors`, with the doubt about the operation as the form's message if they have none.
    pub(super) fn mark(&self, mut errors: FormErrors) -> FormErrors {
        if let Some(doubt) = self.doubt
            && errors.get("form").is_none()
        {
            errors.add("form", doubt);
        }
        errors
    }
}

fn checked_request<T>(
    request: Result<T, FormErrors>,
    mut errors: FormErrors,
) -> Result<T, PostError> {
    match request {
        Ok(request) if errors.is_empty() => Ok(request),
        Ok(_) => Err(PostError::Invalid(errors)),
        Err(more) => {
            errors.merge(more);
            Err(PostError::Invalid(errors))
        }
    }
}

/// A form of a kind its function does not record (an expense goes through [`post_expense`];
/// returns and discounts are only against sales and purchases).
fn wrong_kind() -> PostError {
    let mut errors = FormErrors::default();
    errors.add("form", "unsupported_document");
    PostError::Invalid(errors)
}

/// The help topic that explains an API error `code`, if one does.
pub fn error_help(code: &str) -> Option<HelpTopic> {
    match code {
        "layer_consumed" => Some(HelpTopic::InventoryAdjustment),
        "opening_exists" => Some(HelpTopic::Opening),
        "insufficient_stock_at_date" | "serial_unavailable_at_date" => {
            Some(HelpTopic::CancelAndCorrect)
        }
        _ => None,
    }
}

/// `error` with the request line it names turned into the line of the form: `sent` are the form
/// indexes of the lines that were sent, for a form that leaves its blank lines out.
pub(super) fn on_form_line(
    mut error: ClientError,
    mut sent: impl Iterator<Item = usize>,
) -> ClientError {
    if let ClientError::Api { details, .. } = &mut error {
        *details = details
            .take()
            .and_then(|details| sent.nth(details.line))
            .map(|line| ErrorDetails { line });
    }
    error
}

/// An API refusal shown on the form: on the line its details name (its quantity for a stock
/// error, its serial numbers otherwise), on the date of a closed period or of an operation dated
/// before its document, and always as the form's message.
pub(super) fn refusal(error: ClientError) -> PostError {
    refusal_in("lines", error)
}

/// What `Messages.error-text` puts in the text of an API error: the API's message, or, for a
/// refusal by date, only what is missing ("Harina · 2027-11-10 · 3"), as the translated text says
/// the rest. Empty when such a refusal cannot be read.
pub(super) fn refusal_detail(code: &str, message: &str) -> String {
    match MissingAtDate::parse(code, message) {
        Some(MissingAtDate::Stock {
            product,
            date,
            available,
        }) => format!("{product} · {date} · {available}"),
        Some(MissingAtDate::Serial { serial, date }) => format!("{serial} · {date}"),
        None if matches!(
            code,
            "insufficient_stock_at_date" | "serial_unavailable_at_date"
        ) =>
        {
            String::new()
        }
        None => message.to_owned(),
    }
}

/// [`refusal`] for a form whose lines are keyed `list[i].<field>`.
pub(super) fn refusal_in(list: &str, error: ClientError) -> PostError {
    let ClientError::Api {
        status: 409 | 422,
        code,
        message,
        details,
    } = &error
    else {
        return PostError::Failed(error);
    };
    let mut errors = FormErrors::default();
    let line = details.as_ref().map(|details| details.line);
    match (code.as_str(), line) {
        ("insufficient_stock" | "insufficient_stock_at_date" | "layer_consumed", Some(index)) => {
            errors.add(list_key(list, index, "quantity"), code);
        }
        (_, Some(index)) => errors.add(list_key(list, index, "serials"), code),
        ("period_closed" | "before_source_date", None) => errors.add("date", code),
        _ => {}
    }
    errors.add("form", code);
    errors.add("form_detail", &refusal_detail(code, message));
    if let Some(topic) = error_help(code) {
        errors.add("form_help", topic.key());
    }
    PostError::Invalid(errors)
}

/// Checks and records `form`; `base` is the base currency, `products` the catalog (for the
/// serial number rules) and `accounts` the money accounts (for the currency of a cash payment).
pub async fn post_document(
    client: &ApiClient,
    key: DraftKey,
    form: &DocumentForm,
    base: Currency,
    products: &[ProductDto],
    accounts: &[MoneyAccountDto],
) -> Result<PostedDocument, PostError> {
    let errors = form.check_products(products);
    let response = match form.kind {
        DocumentKind::Sale => {
            let request = checked_request(form.to_sale(base, accounts), errors)?;
            client.sale(key.uuid(), &request).await
        }
        DocumentKind::Purchase => {
            let request = checked_request(form.to_purchase(base, accounts), errors)?;
            client.purchase(key.uuid(), &request).await
        }
        DocumentKind::Expense => return Err(wrong_kind()),
    };
    response.map(PostedDocument::from).map_err(refusal)
}

/// Checks and records the expense `form`, read like [`post_document`].
pub async fn post_expense(
    client: &ApiClient,
    key: DraftKey,
    form: &ExpenseForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts)
        .map_err(PostError::Invalid)?;
    client
        .expense(key.uuid(), &request)
        .await
        .map(PostedDocument::from)
        .map_err(refusal)
}

/// Checks and records the return `form`: a customer return against a sale, a return to the
/// supplier against a purchase. `409 layer_consumed` (the purchase's stock was already used)
/// comes back with the inventory adjustment help.
pub async fn post_return(
    client: &ApiClient,
    key: DraftKey,
    form: &ReturnForm,
) -> Result<PostedDocument, PostError> {
    let response = match form.source_kind {
        DocumentKind::Sale => {
            let request = form.to_customer_return().map_err(PostError::Invalid)?;
            client.customer_return(key.uuid(), &request).await
        }
        DocumentKind::Purchase => {
            let request = form.to_supplier_return().map_err(PostError::Invalid)?;
            client.supplier_return(key.uuid(), &request).await
        }
        DocumentKind::Expense => return Err(wrong_kind()),
    };
    response.map(PostedDocument::from).map_err(|error| {
        let sent = (0..form.lines.len()).filter(|&index| !form.lines[index].is_blank());
        refusal(on_form_line(error, sent))
    })
}

/// Checks and records the discount `form` on a sale or a purchase.
pub async fn post_discount(
    client: &ApiClient,
    key: DraftKey,
    form: &DiscountForm,
) -> Result<PostedDocument, PostError> {
    let request = form.to_request().map_err(PostError::Invalid)?;
    let response = match form.source_kind {
        DocumentKind::Sale => client.sale_discount(key.uuid(), &request).await,
        DocumentKind::Purchase => client.purchase_discount(key.uuid(), &request).await,
        DocumentKind::Expense => return Err(wrong_kind()),
    };
    response.map(PostedDocument::from).map_err(refusal)
}

/// The refusal of a return or discount against an operation that is not a sale or a purchase.
fn not_a_document() -> ClientError {
    ClientError::Api {
        status: 422,
        code: "validation_error".to_owned(),
        message: "the operation is not a sale or a purchase".to_owned(),
        details: None,
    }
}

/// The quantities already returned from a line cannot be added up: the document cannot be
/// prefilled, rather than prefilled with a wrong quantity.
fn quantity_overflow() -> ClientError {
    ClientError::Api {
        status: 422,
        code: "quantity_overflow".to_owned(),
        message: "the quantities already returned are too large to add up".to_owned(),
        details: None,
    }
}

/// What the active returns of `source` (a sale or a purchase) already took back, by source line
/// number. The API does not give it with the document, so its returns are listed (they are
/// never dated before it and name it as `related_id`) and their lines added up.
pub async fn returned_quantities(
    client: &ApiClient,
    source: &OperationDto,
) -> Result<HashMap<i32, Quantity>, ClientError> {
    let mut taken = HashMap::new();
    let Some(kind) = DocumentKind::of_operation(source.kind).and_then(DocumentKind::return_kind)
    else {
        return Ok(taken);
    };
    let mut returns = Vec::new();
    let mut cursor = None;
    loop {
        let query = OperationsQuery {
            kind: Some(kind),
            from: Some(source.date),
            to: None,
            status: Some(OperationStatus::Active),
            contact_id: source.contact_id,
            limit: Some(PAGE_LIMIT),
            cursor,
        };
        let page = client.operations(&query).await?;
        returns.extend(
            page.operations
                .iter()
                .filter(|operation| operation.related_id == Some(source.id))
                .map(|operation| operation.id),
        );
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    for id in returns {
        for line in client.operation(id).await?.operation.lines {
            if let (Some(line_no), Some(quantity)) = (line.source_line_no, line.quantity) {
                let sum = taken.entry(line_no).or_insert(Quantity::ZERO);
                *sum = sum.checked_add(quantity).map_err(|_| quantity_overflow())?;
            }
        }
    }
    Ok(taken)
}

/// The return of the sale or purchase `operation_id`, dated `date` and prefilled with what can
/// still come back (see [`ReturnForm::prefill`]); `products` tell which are serial-tracked.
pub async fn prefill_return(
    client: &ApiClient,
    operation_id: Uuid,
    products: &[ProductDto],
    date: &str,
) -> Result<ReturnForm, ClientError> {
    let detail = client.operation(operation_id).await?.operation;
    let returned = returned_quantities(client, &detail.header).await?;
    ReturnForm::prefill(&detail, &returned, products, date).ok_or_else(not_a_document)
}

/// The discount on the sale or purchase `operation_id`, dated `date`, with every line of it.
pub async fn prefill_discount(
    client: &ApiClient,
    operation_id: Uuid,
    date: &str,
) -> Result<DiscountForm, ClientError> {
    let detail = client.operation(operation_id).await?.operation;
    DiscountForm::prefill(&detail, date).ok_or_else(not_a_document)
}

/// The suggested exchange rate of `currency` to the base currency on `date` (§7.2), or `None`
/// when there is none: no source is configured (`409 fx_source_disabled`), the source failed or
/// the currency has no source. The rate field stays editable either way.
pub async fn suggest_rate(client: &ApiClient, currency: &str, date: NaiveDate) -> Option<String> {
    let query = SuggestedRateQuery {
        currency: currency.to_owned(),
        date,
    };
    match client.suggested_rate(&query).await {
        Ok(suggested) => Some(suggested.rate),
        Err(error) => {
            if error.code() != "fx_source_disabled" {
                tracing::warn!(%error, "no exchange rate could be suggested");
            }
            None
        }
    }
}

/// Keeps a suggested exchange rate from overwriting what the user typed. Every change of the
/// currency, the date or the rate makes the suggestions asked for before it stale.
#[derive(Debug, Default)]
pub struct RateGuard {
    epoch: u64,
    /// The rate field holds a suggestion the user has not changed.
    suggested: bool,
}

/// Which suggestion an answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateTicket(u64);

/// A suggestion asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateRequest {
    pub ticket: RateTicket,
    /// The rate field holds an untouched suggestion for the old currency or date: empty it.
    pub clear_suggestion: bool,
}

impl RateGuard {
    /// The currency or the date changed: a new suggestion is asked for.
    pub fn ask(&mut self) -> RateRequest {
        self.epoch += 1;
        RateRequest {
            ticket: RateTicket(self.epoch),
            clear_suggestion: std::mem::take(&mut self.suggested),
        }
    }

    /// The user typed a rate: no suggestion asked for so far replaces it.
    pub fn typed(&mut self) {
        self.invalidate();
    }

    /// A new document or a sign-out: every suggestion asked for is stale.
    pub fn invalidate(&mut self) {
        self.epoch += 1;
        self.suggested = false;
    }

    /// The form leaves the view with its rate: every suggestion asked for is stale, but one that
    /// is on the field stays a suggestion, so that another date asks for a new one.
    pub fn pause(&mut self) {
        self.epoch += 1;
    }

    /// Whether the rate field holds a suggestion the user has not changed.
    pub fn is_suggestion(&self) -> bool {
        self.suggested
    }

    /// A form was put back with its rate, a suggestion or a typed one.
    pub fn restore(&mut self, suggested: bool) {
        self.epoch += 1;
        self.suggested = suggested;
    }

    /// Whether the suggestion for `ticket` may fill the rate field, which holds `field`: only
    /// the latest one, and only into an empty field. When it may, the field holds a suggestion.
    pub fn accept(&mut self, ticket: RateTicket, field: &str) -> bool {
        if ticket.0 != self.epoch || !field.trim().is_empty() {
            return false;
        }
        self.suggested = true;
        true
    }
}

/// A warning of a posted document, ready for `Messages.warning-text(code, detail)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningNote {
    pub code: String,
    /// The product or money account it is about, or for a code the app does not know the API's
    /// message.
    pub detail: String,
    /// The `HelpTopic` key that explains it; empty for none.
    pub help_topic: &'static str,
}

/// The warnings of a posted document, with the names of what they are about.
pub fn warning_notes(
    warnings: &[Warning],
    products: &[ProductDto],
    accounts: &[MoneyAccountDto],
) -> Vec<WarningNote> {
    warnings
        .iter()
        .map(|warning| {
            let product = warning
                .product_id
                .and_then(|id| products.iter().find(|product| product.id == id))
                .map(|product| product.name.clone());
            let account = warning
                .money_account_id
                .and_then(|id| accounts.iter().find(|account| account.id == id))
                .map(|account| account.name.clone());
            let (detail, help_topic) = match warning.code.as_str() {
                "serial_suggested" => (
                    product.unwrap_or_else(|| warning.message.clone()),
                    HelpTopic::SerialThreshold.key(),
                ),
                "negative_balance" => (account.unwrap_or_else(|| warning.message.clone()), ""),
                "rate_deviation" => (String::new(), HelpTopic::FixRate.key()),
                _ => (warning.message.clone(), ""),
            };
            WarningNote {
                code: warning.code.clone(),
                detail,
                help_topic,
            }
        })
        .collect()
}

/// The latest documents of `kind`, newest first.
pub async fn recent_documents(
    client: &ApiClient,
    kind: DocumentKind,
) -> Result<Vec<OperationDto>, ClientError> {
    let query = OperationsQuery {
        kind: Some(kind.operation_kind()),
        from: None,
        to: None,
        status: None,
        contact_id: None,
        limit: Some(RECENT_LIMIT),
        cursor: None,
    };
    Ok(client.operations(&query).await?.operations)
}

/// An operation in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRow {
    pub id: Uuid,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `Messages.kind-text` key: the operation's kind, such as `sale`.
    pub kind_key: &'static str,
    /// The contact's name; empty when there is none.
    pub contact: String,
    pub currency: String,
    pub memo: String,
    /// `Messages.label-text` key: `active` or `cancelled`.
    pub status_key: &'static str,
}

/// The operations for a list, with the names of their contacts.
pub fn operation_rows(operations: &[OperationDto], contacts: &[ContactDto]) -> Vec<OperationRow> {
    operations
        .iter()
        .map(|operation| OperationRow {
            id: operation.id,
            date: operation.date.to_string(),
            kind_key: operation.kind.key(),
            contact: contact_name(contacts, operation.contact_id),
            currency: operation.currency.clone(),
            memo: operation.memo.clone(),
            status_key: operation.status.key(),
        })
        .collect()
}

pub(super) fn contact_name(contacts: &[ContactDto], id: Option<Uuid>) -> String {
    id.and_then(|id| contacts.iter().find(|contact| contact.id == id))
        .map(|contact| contact.name.clone())
        .unwrap_or_default()
}

/// A return or a discount being typed against a sale or a purchase.
#[derive(Debug, Clone)]
enum Credit {
    Return(ReturnForm),
    Discount(DiscountForm),
}

impl Credit {
    fn source_kind(&self) -> DocumentKind {
        match self {
            Credit::Return(form) => form.source_kind,
            Credit::Discount(form) => form.source_kind,
        }
    }

    /// The sale or purchase it is against.
    fn source(&self) -> Uuid {
        match self {
            Credit::Return(form) => form.source_operation_id,
            Credit::Discount(form) => form.source_operation_id,
        }
    }

    /// What it records.
    fn operation_kind(&self) -> OperationKind {
        let sale = self.source_kind() == DocumentKind::Sale;
        match (self, sale) {
            (Credit::Return(_), true) => OperationKind::CustomerReturn,
            (Credit::Return(_), false) => OperationKind::SupplierReturn,
            (Credit::Discount(_), true) => OperationKind::SaleDiscount,
            (Credit::Discount(_), false) => OperationKind::PurchaseDiscount,
        }
    }

    /// Whether something is typed on it, whatever its date and where its refund goes. A return
    /// starts with the quantities that can still come back.
    fn typed(&self) -> bool {
        match self {
            Credit::Return(form) => {
                !form.memo.trim().is_empty()
                    || form.lines.iter().any(|line| {
                        line.quantity != line.returnable.to_string() || !line.serials.is_empty()
                    })
            }
            Credit::Discount(form) => {
                !form.memo.trim().is_empty()
                    || form
                        .lines
                        .iter()
                        .any(|line| !line.subtotal.trim().is_empty())
            }
        }
    }

    /// The `Credits.mode` of its form.
    fn mode(&self) -> &'static str {
        match self {
            Credit::Return(_) => "return",
            Credit::Discount(_) => "discount",
        }
    }
}

/// What a form put back on its screen was.
#[derive(Debug, Clone, Copy)]
struct Origin {
    /// A corrected document (§7.7).
    corrected: bool,
    /// Its rate is a suggestion that the user has not changed.
    suggested: bool,
}

/// What was on a document screen when another document kind was opened, to put it back as it was.
#[derive(Debug, Default)]
struct Parked {
    /// The document and its key; `None` for an empty form.
    document: Option<(Draft, FormKey, Origin)>,
    /// The return or discount that was open.
    credit: Option<(Credit, FormKey)>,
}

/// What the sale, purchase and expense screens loaded, and how their drop-downs map to ids.
#[derive(Debug, Default)]
pub(super) struct DocumentData {
    /// The document on screen; the lists below are empty until its first load ends.
    shown: Option<DocumentKind>,
    products: Vec<ProductDto>,
    contacts: Vec<ContactDto>,
    accounts: Vec<MoneyAccountDto>,
    categories: Vec<CategoryDto>,
    recent: Vec<OperationDto>,
    /// The ids behind the product, category and contact drop-downs after their first entry
    /// ("Choose a product", "Choose a category", "No contact"), and behind the money account
    /// drop-down, in order.
    product_ids: Vec<Uuid>,
    category_ids: Vec<Uuid>,
    contact_ids: Vec<Uuid>,
    account_ids: Vec<Uuid>,
    /// The VAT choices of a line's drop-down, in order.
    taxes: Vec<TaxChoice>,
    /// The ids of the latest documents, in list order, and the highlighted one.
    recent_ids: Vec<Uuid>,
    selected: Option<Uuid>,
    /// The key of the document on the form.
    key: FormKey,
    /// The return or discount on screen, as last read from or put on the form, and its key.
    credit: Option<Credit>,
    credit_key: FormKey,
    /// The ids behind the refund drop-down after its first entry ("No refund account").
    refund_ids: Vec<Uuid>,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
    /// Drops a suggested rate asked for before the last change of the currency, the date or the
    /// rate, so it never overwrites what the user typed.
    rate: RateGuard,
    /// What was typed on the screens of the other kinds: it goes back, with its keys, when its
    /// kind opens. Signing out drops it.
    parked: HashMap<DocumentKind, Parked>,
    /// The returns and discounts closed before the server said whether it recorded them: opening
    /// the same one again brings it back with its key.
    unanswered: Vec<(Credit, FormKey)>,
}

impl DocumentData {
    /// The screen of the parked corrected form, if there is one.
    pub(super) fn parked_correction(&self) -> Option<Screen> {
        self.parked
            .iter()
            .find(|(_, parked)| matches!(&parked.document, Some((.., origin)) if origin.corrected))
            .map(|(kind, _)| kind.screen())
    }

    /// The documents, returns and discounts that nobody knows whether they were recorded, also
    /// the ones closed without an answer.
    pub(super) fn doubtful_forms(&self) -> Vec<DoubtfulForm> {
        let mut forms = Vec::new();
        for kind in [
            DocumentKind::Sale,
            DocumentKind::Purchase,
            DocumentKind::Expense,
        ] {
            let mut add = |key: &FormKey, credit: Option<&Credit>, on_view: bool| {
                if key.unanswered() {
                    forms.push(DoubtfulForm {
                        screen: kind.screen(),
                        kind: credit.map(Credit::operation_kind),
                        on_view,
                    });
                }
            };
            if self.shown == Some(kind) {
                add(&self.key, None, self.credit.is_none());
                if let Some(credit) = &self.credit {
                    add(&self.credit_key, Some(credit), true);
                }
            } else if let Some(parked) = self.parked.get(&kind) {
                if let Some((_, key, _)) = &parked.document {
                    add(key, None, parked.credit.is_none());
                }
                if let Some((credit, key)) = &parked.credit {
                    add(key, Some(credit), true);
                }
            }
            for (credit, key) in &self.unanswered {
                if credit.source_kind() == kind {
                    add(key, Some(credit), false);
                }
            }
        }
        forms
    }

    /// The key of the document sent with `sent`, on the form or parked.
    fn document_key(&mut self, sent: DraftKey) -> Option<&mut FormKey> {
        let parked = self
            .parked
            .values_mut()
            .filter_map(|parked| parked.document.as_mut())
            .map(|(_, key, _)| key);
        std::iter::once(&mut self.key)
            .chain(parked)
            .find(|key| key.is(sent))
    }

    /// The key of the return or discount sent with `sent`, on its form, parked or closed.
    fn sent_credit_key(&mut self, sent: DraftKey) -> Option<&mut FormKey> {
        let open = self.credit.is_some().then_some(&mut self.credit_key);
        let parked = self
            .parked
            .values_mut()
            .filter_map(|parked| parked.credit.as_mut())
            .map(|(_, key)| key);
        let closed = self.unanswered.iter_mut().map(|(_, key)| key);
        open.into_iter()
            .chain(parked)
            .chain(closed)
            .find(|key| key.is(sent))
    }

    /// What was sent with `sent` is recorded: it is not waiting off screen any more.
    fn drop_recorded(&mut self, sent: DraftKey) {
        for parked in self.parked.values_mut() {
            parked.document.take_if(|(_, key, _)| key.is(sent));
            parked.credit.take_if(|(_, key)| key.is(sent));
        }
        self.parked
            .retain(|_, parked| parked.document.is_some() || parked.credit.is_some());
        self.unanswered.retain(|(_, key)| !key.is(sent));
    }
}

/// What the form's drop-downs point at, by id, so it survives a reload or a language change.
struct Chosen {
    contact: Option<Uuid>,
    account: Option<Uuid>,
    products: Vec<Option<Uuid>>,
    categories: Vec<Option<Uuid>>,
    taxes: Vec<Option<TaxChoice>>,
}

/// The id at drop-down `index`, whose first `offset` entries have none.
pub(super) fn id_at(ids: &[Uuid], index: i32, offset: usize) -> Option<Uuid> {
    usize::try_from(index)
        .ok()
        .and_then(|index| index.checked_sub(offset))
        .and_then(|index| ids.get(index).copied())
}

/// The drop-down index of `id`, whose first `offset` entries have none; the first entry when it
/// is not offered.
pub(super) fn index_of(ids: &[Uuid], id: Option<Uuid>, offset: usize) -> i32 {
    id.and_then(|id| ids.iter().position(|item| *item == id))
        .and_then(|index| i32::try_from(index + offset).ok())
        .unwrap_or(0)
}

fn tax_at(taxes: &[TaxChoice], index: i32) -> Option<TaxChoice> {
    usize::try_from(index)
        .ok()
        .and_then(|index| taxes.get(index).copied())
}

pub(super) fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn blank_line() -> DocumentLine {
    DocumentLine::default()
}

fn document_errors(errors: &FormErrors) -> DocumentErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    DocumentErrors {
        date: get("date"),
        contact: get("contact_id"),
        currency: get("currency"),
        rate: get("rate"),
        memo: get("memo"),
        money_account: get("payment.money_account_id"),
        amount: get("payment.amount"),
        due_date: get("payment.due_date"),
        lines: get("lines"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn credit_errors(errors: &FormErrors) -> CreditErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    CreditErrors {
        date: get("date"),
        refund_account: get("refund_account_id"),
        memo: get("memo"),
        lines: get("lines"),
        form: get("form"),
        form_detail: get("form_detail"),
        form_help: get("form_help"),
    }
}

/// The toast for a refusal that came back after its form left the screen. `kept` is the screen
/// that still has the form with what was typed, if any: when nobody knows whether the operation
/// was recorded, the toast sends the user back there, because the form on view is another one.
pub(super) fn left_behind(errors: &FormErrors, kept: Option<Screen>) -> UiError {
    match errors.get("form") {
        Some("unconfirmed" | "unconfirmed_refused") => match kept {
            Some(screen) => UiError::Message {
                code: "unconfirmed_kept".to_owned(),
                fallback: screen.key().to_owned(),
            },
            None => UiError::Message {
                code: "unconfirmed_gone".to_owned(),
                fallback: String::new(),
            },
        },
        Some(code) => UiError::Message {
            code: code.to_owned(),
            fallback: errors.get("form_detail").unwrap_or_default().to_owned(),
        },
        None => UiError::Message {
            code: "not_posted".to_owned(),
            fallback: String::new(),
        },
    }
}

/// Whether the toast on view sends the user back to the form kept on the screen `key`. It has to
/// go once that screen opens, where the form says it itself: after the retry the form is empty and
/// has a new key, and typing the operation again would record it twice.
pub(super) fn doubt_toast_of(app: &AppWindow, key: &str) -> bool {
    app.get_toast_code() == "unconfirmed_kept" && app.get_toast_detail() == key
}

/// Today on this computer, `YYYY-MM-DD`.
pub(super) fn today() -> String {
    chrono::Local::now().date_naive().to_string()
}

/// A sale, purchase or expense read from the form, or to put on it.
#[derive(Debug, Clone)]
enum Draft {
    Document(DocumentForm),
    Expense(ExpenseForm),
}

impl Controller {
    pub(super) fn wire_documents(&self, app: &AppWindow) {
        let documents = app.global::<Documents>();
        let this = self.clone();
        documents.on_header_edited(move |field| this.document_header_edited(&field));
        let this = self.clone();
        documents.on_add_line(move || this.add_document_line());
        let this = self.clone();
        documents.on_remove_line(move |row| this.remove_document_line(row));
        let this = self.clone();
        documents.on_edit_line(move |row, field, text| this.edit_document_line(row, &field, &text));
        let this = self.clone();
        documents.on_choose_line(move |row, field, index| {
            this.choose_document_line(row, &field, index);
        });
        let this = self.clone();
        documents.on_post(move || this.post_document());
        let this = self.clone();
        documents.on_clear(move || {
            this.with_window(|app| {
                this.new_document(app);
                this.render_documents(app);
            });
            this.next_corrected_document();
        });
        let this = self.clone();
        documents.on_select_recent(move |row| this.select_recent(row));
        let this = self.clone();
        documents.on_start_credit(move |mode| this.start_credit(&mode));
        let credits = app.global::<Credits>();
        let this = self.clone();
        credits.on_edit_line(move |row, field, text| this.edit_credit_line(row, &field, &text));
        let this = self.clone();
        credits.on_post(move || this.post_credit());
        let this = self.clone();
        credits.on_close(move || this.close_credit_form());
    }

    /// The base currency of the session, if someone is signed in.
    pub(super) fn base_currency(&self) -> Option<Currency> {
        self.lock()
            .session
            .as_ref()
            .map(|session| session.settings.base_currency)
    }

    /// The document kind of the screen on view, if it records one.
    fn kind_on_screen(app: &AppWindow) -> Option<DocumentKind> {
        Screen::from_key(&app.get_current_screen()).and_then(DocumentKind::of)
    }

    /// The shell opened the screen `key`: a sale, purchase or expense screen loads its catalogs
    /// and its latest documents. What was typed on each of them stays there: opening another one
    /// parks it, with its key, until its kind opens again.
    pub(super) fn open_documents(&self, key: &str) {
        let Some(kind) = Screen::from_key(key).and_then(DocumentKind::of) else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let data = &mut self.lock().documents;
            data.generation += 1;
            data.generation
        };
        self.with_window(|app| self.switch_document(app, kind));
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let loaded = tokio::try_join!(
                    client.products(),
                    client.contacts(),
                    client.money_accounts(),
                    client.categories(),
                    recent_documents(&client, kind),
                );
                loaded.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().documents.generation != generation {
                    return;
                }
                match result {
                    Ok((products, contacts, accounts, categories, recent)) => {
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.documents;
                            data.products = products.products;
                            data.contacts = contacts.contacts;
                            data.accounts = accounts.money_accounts;
                            data.categories = categories.categories;
                            data.recent_ids = recent.iter().map(|operation| operation.id).collect();
                            data.recent = recent;
                            data.selected = None;
                        }
                        this.with_window(|app| {
                            let documents = app.global::<Documents>();
                            documents.set_selection_epoch(
                                documents.get_selection_epoch().wrapping_add(1),
                            );
                            documents.set_row_selected(false);
                            this.render_documents(app);
                            this.place_corrected_document(app, kind);
                        });
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Shows the form of `kind`: what is on the form of the kind on view is parked, and what was
    /// parked of `kind` comes back.
    fn switch_document(&self, app: &AppWindow, kind: DocumentKind) {
        let shown = self.lock().documents.shown;
        if shown == Some(kind) {
            return;
        }
        let typed = self.document_typed(app);
        let corrected = self.holds_correction(CorrectionForm::Documents);
        let draft = self.read_draft(app);
        self.read_credit(app);
        let back = {
            let mut inner = self.lock();
            let mut old = std::mem::take(&mut inner.documents);
            let origin = Origin {
                corrected,
                suggested: old.rate.is_suggestion(),
            };
            if let Some(shown) = shown {
                let parked = Parked {
                    document: draft
                        .filter(|_| typed || corrected || old.key.unsettled())
                        .map(|draft| (draft, old.key, origin)),
                    credit: old.credit.take().map(|credit| (credit, old.credit_key)),
                };
                if parked.document.is_some() || parked.credit.is_some() {
                    old.parked.insert(shown, parked);
                }
            }
            let back = old.parked.remove(&kind).unwrap_or_default();
            old.rate.invalidate();
            // The lists stay until the ones of this kind are read, so that what comes back finds
            // what its drop-downs point at.
            inner.documents = DocumentData {
                shown: Some(kind),
                products: old.products,
                contacts: old.contacts,
                accounts: old.accounts,
                categories: old.categories,
                generation: old.generation,
                rate: old.rate,
                parked: old.parked,
                unanswered: old.unanswered,
                ..DocumentData::default()
            };
            back
        };
        close_credit(app);
        app.global::<Documents>().set_row_selected(false);
        self.new_document(app);
        self.render_documents(app);
        if let Some((draft, key, origin)) = back.document {
            self.put_document(app, &draft, key, origin);
            if origin.corrected {
                self.correction_on_form(CorrectionForm::Documents, kind.screen());
            }
        }
        if let Some((credit, key)) = back.credit {
            self.put_credit(app, credit, key);
        }
    }

    /// Whether something is typed on the document form, whatever its date and its way to pay.
    fn document_typed(&self, app: &AppWindow) -> bool {
        if self.lock().documents.shown.is_none() {
            return false;
        }
        let documents = app.global::<Documents>();
        let typed = |text: SharedString| !text.trim().is_empty();
        documents.get_contact_index() > 0
            || typed(documents.get_memo())
            || typed(documents.get_amount())
            || typed(documents.get_due_date())
            || documents.get_currency() != documents.get_base_currency()
            || documents.get_lines().iter().any(|line| {
                line.product_index > 0
                    || line.category_index > 0
                    || typed(line.description)
                    || typed(line.quantity)
                    || typed(line.unit_price)
                    || typed(line.serials)
            })
    }

    /// The documents, returns and discounts typed and not recorded, on view or parked.
    pub(super) fn typed_documents(&self, app: &AppWindow) -> Vec<FormName> {
        let typed = self.document_typed(app) || self.holds_correction(CorrectionForm::Documents);
        self.read_credit(app);
        let inner = self.lock();
        let data = &inner.documents;
        let mut forms = Vec::new();
        for kind in [
            DocumentKind::Sale,
            DocumentKind::Purchase,
            DocumentKind::Expense,
        ] {
            let parked = data.parked.get(&kind);
            let (document, credit) = if data.shown == Some(kind) {
                let credit = data.credit.as_ref();
                (
                    typed || data.key.unsettled(),
                    credit.map(|credit| (credit, &data.credit_key)),
                )
            } else {
                (
                    parked.is_some_and(|parked| parked.document.is_some()),
                    parked.and_then(|parked| {
                        parked.credit.as_ref().map(|(credit, key)| (credit, key))
                    }),
                )
            };
            let credit = credit
                .filter(|(credit, key)| credit.typed() || key.unsettled())
                .map(|(credit, _)| credit);
            if document {
                forms.push((kind.screen(), None));
            }
            forms.extend(credit.map(|credit| (kind.screen(), Some(credit.operation_kind()))));
        }
        forms
    }

    /// The lists were just loaded: a corrected document of `kind` (§7.7) waiting for this screen
    /// goes on the form. It never takes the place of a document, a return or a discount that is
    /// being typed or may be recorded: a message asks to record or clear that one first.
    fn place_corrected_document(&self, app: &AppWindow, kind: DocumentKind) {
        let documents = app.global::<Documents>();
        if !self.document_staged(kind) {
            documents.set_correction_waiting(false);
            return;
        }
        let taken = {
            let inner = self.lock();
            inner.documents.credit.is_some() || inner.documents.key.unsettled()
        };
        if taken || self.document_typed(app) {
            documents.set_correction_waiting(true);
            return;
        }
        let draft = match self.take_correction(|draft| draft.document_kind() == Some(kind)) {
            Some(CorrectionDraft::Document(form)) => Draft::Document(form),
            Some(CorrectionDraft::Expense(form)) => Draft::Expense(form),
            _ => return,
        };
        documents.set_correction_waiting(false);
        let origin = Origin {
            corrected: true,
            suggested: false,
        };
        self.put_document(app, &draft, FormKey::default(), origin);
        self.correction_on_form(CorrectionForm::Documents, kind.screen());
    }

    /// Whether a corrected document of `kind` waits for its screen.
    fn document_staged(&self, kind: DocumentKind) -> bool {
        self.staged_correction(|draft| (draft.document_kind() == Some(kind)).then_some(()))
            .is_some()
    }

    /// The form was emptied: a corrected document that waited for it goes on it, once the lists
    /// are read again.
    fn next_corrected_document(&self) {
        let shown = self.lock().documents.shown;
        if let Some(kind) = shown.filter(|kind| self.document_staged(*kind)) {
            self.open_documents(kind.screen().key());
        }
    }

    /// "Back to the form": the return or discount closes. One that may be recorded is kept aside,
    /// so that opening it again does not record it twice.
    fn close_credit_form(&self) {
        self.with_window(|app| {
            self.read_credit(app);
            {
                let data = &mut self.lock().documents;
                if let Some(credit) = data.credit.take()
                    && data.credit_key.unanswered()
                {
                    data.unanswered.push((credit, data.credit_key));
                }
            }
            close_credit(app);
            app.global::<Documents>().set_correction_waiting(false);
            self.recheck_forms(app);
        });
        self.next_corrected_document();
    }

    /// Opens the form of `credit`, a return or a discount, with its `key`.
    fn put_credit(&self, app: &AppWindow, credit: Credit, key: FormKey) {
        {
            let data = &mut self.lock().documents;
            data.credit = Some(credit);
            data.credit_key = key;
        }
        self.render_credit(app);
        self.recheck_forms(app);
    }

    /// The session ended by itself: what is typed stays, with its keys. No answer will come for
    /// what was being sent.
    pub(super) fn suspend_documents(&self, app: &AppWindow) {
        self.leave_documents();
        let (document, credit) = {
            let data = &mut self.lock().documents;
            for parked in data.parked.values_mut() {
                if let Some((_, key, _)) = &mut parked.document {
                    key.interrupted();
                }
                if let Some((_, key)) = &mut parked.credit {
                    key.interrupted();
                }
            }
            for (_, key) in &mut data.unanswered {
                key.interrupted();
            }
            (data.key.interrupted(), data.credit_key.interrupted())
        };
        if let Some(errors) = document {
            self.show_document_errors(app, &errors);
        }
        if let Some(errors) = credit {
            self.show_credit_errors(app, &errors);
        }
    }

    /// The sale, purchase or expense on the form, if one is shown.
    fn read_draft(&self, app: &AppWindow) -> Option<Draft> {
        self.read_expense(app)
            .map(Draft::Expense)
            .or_else(|| self.read_document(app).map(Draft::Document))
    }

    /// Puts `draft`, a corrected document (§7.7) or a parked one, with its `key` on the form of the
    /// screen on view, if it is the screen of its kind: the drop-downs point at its contact,
    /// account, products, categories and VAT by id (one that is no longer offered shows the
    /// drop-down's first entry, and a warning names it), and a later rate suggestion only
    /// replaces a rate that was one.
    fn put_document(&self, app: &AppWindow, draft: &Draft, key: FormKey, origin: Origin) {
        let documents = app.global::<Documents>();
        let (date, contact_id, currency, rate, memo, payment) = match draft {
            Draft::Document(form) => (
                &form.date,
                form.contact_id,
                &form.currency,
                &form.rate,
                &form.memo,
                &form.payment,
            ),
            Draft::Expense(form) => (
                &form.date,
                form.contact_id,
                &form.currency,
                &form.rate,
                &form.memo,
                &form.payment,
            ),
        };
        let (contact_index, account_index, lines, changed) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            let fits = match draft {
                Draft::Document(form) => data.shown == Some(form.kind),
                Draft::Expense(_) => data.shown == Some(DocumentKind::Expense),
            };
            if !fits {
                return;
            }
            data.key = key;
            data.rate.restore(origin.suggested);
            data.credit = None;
            let tax_index = |tax: TaxChoice| {
                data.taxes
                    .iter()
                    .position(|item| *item == tax)
                    .and_then(|index| i32::try_from(index).ok())
                    .unwrap_or(0)
            };
            let lines: Vec<DocumentLine> = match draft {
                Draft::Document(form) => form
                    .lines
                    .iter()
                    .map(|line| DocumentLine {
                        product_index: index_of(&data.product_ids, line.product_id, 1),
                        quantity: line.quantity.as_str().into(),
                        unit_price: line.unit_price.as_str().into(),
                        tax_index: tax_index(line.tax),
                        serials: line.serials.join(", ").into(),
                        serial_tracked: line
                            .product_id
                            .filter(|id| data.product_ids.contains(id))
                            .and_then(|id| data.products.iter().find(|product| product.id == id))
                            .is_some_and(|product| product.serial_tracked),
                        ..DocumentLine::default()
                    })
                    .collect(),
                Draft::Expense(form) => form
                    .lines
                    .iter()
                    .map(|line| DocumentLine {
                        category_index: index_of(&data.category_ids, line.category_id, 1),
                        description: line.description.as_str().into(),
                        unit_price: line.subtotal.as_str().into(),
                        tax_index: tax_index(line.tax),
                        ..DocumentLine::default()
                    })
                    .collect(),
            };
            let account = match payment {
                PaymentForm::Cash {
                    money_account_id, ..
                } => *money_account_id,
                PaymentForm::Credit { .. } => None,
            };
            let gone = |ids: &[Uuid], id: Option<Uuid>| id.is_some_and(|id| !ids.contains(&id));
            let mut changed = Vec::new();
            if gone(&data.contact_ids, contact_id) {
                changed.push("contact");
            }
            if gone(&data.account_ids, account) {
                changed.push("account");
            }
            let (products, categories, taxes): (Vec<_>, Vec<_>, Vec<_>) = match draft {
                Draft::Document(form) => (
                    form.lines.iter().map(|line| line.product_id).collect(),
                    Vec::new(),
                    form.lines.iter().map(|line| line.tax).collect(),
                ),
                Draft::Expense(form) => (
                    Vec::new(),
                    form.lines.iter().map(|line| line.category_id).collect(),
                    form.lines.iter().map(|line| line.tax).collect(),
                ),
            };
            if products.iter().any(|id| gone(&data.product_ids, *id)) {
                changed.push("product");
            }
            if categories.iter().any(|id| gone(&data.category_ids, *id)) {
                changed.push("category");
            }
            if taxes.iter().any(|tax| !data.taxes.contains(tax)) {
                changed.push("tax");
            }
            (
                index_of(&data.contact_ids, contact_id, 1),
                index_of(&data.account_ids, account, 0),
                lines,
                changed,
            )
        };
        close_credit(app);
        documents.set_date(date.as_str().into());
        documents.set_currency(currency.as_str().into());
        documents.set_rate(rate.as_str().into());
        documents.set_memo(memo.as_str().into());
        documents.set_contact_index(contact_index);
        match payment {
            PaymentForm::Cash { amount, .. } => {
                documents.set_payment_index(0);
                documents.set_account_index(account_index);
                documents.set_amount(amount.as_str().into());
                documents.set_due_date("".into());
            }
            PaymentForm::Credit { due_date } => {
                documents.set_payment_index(1);
                documents.set_account_index(0);
                documents.set_amount("".into());
                documents.set_due_date(due_date.as_str().into());
            }
        }
        documents.set_lines(model(if lines.is_empty() {
            vec![blank_line()]
        } else {
            lines
        }));
        documents.set_errors(document_errors(&key.mark(FormErrors::default())));
        self.refresh_preview(app);
        self.warn_changed(app, origin.corrected, &changed);
    }

    /// Another screen opened: loads and rate suggestions still running are dropped.
    pub(super) fn leave_documents(&self) {
        let mut inner = self.lock();
        inner.documents.generation += 1;
        inner.documents.rate.pause();
    }

    /// Empties the sale, purchase and expense screens: after a sign-out.
    pub(super) fn reset_documents(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            let generation = data.generation + 1;
            let mut rate = std::mem::take(&mut data.rate);
            rate.invalidate();
            inner.documents = DocumentData {
                generation,
                rate,
                ..DocumentData::default()
            };
        }
        let documents = app.global::<Documents>();
        documents.set_product_names(ModelRc::default());
        documents.set_category_names(ModelRc::default());
        documents.set_contact_names(ModelRc::default());
        documents.set_account_names(ModelRc::default());
        documents.set_tax_names(ModelRc::default());
        documents.set_payment_names(ModelRc::default());
        documents.set_recent_rows(ModelRc::default());
        documents.set_row_selected(false);
        documents.set_lines(ModelRc::default());
        documents.set_errors(DocumentErrors::default());
        documents.set_correction_waiting(false);
        close_credit(app);
    }

    /// Puts a new, empty document on the form: today, in the base currency, paid now, one line.
    fn new_document(&self, app: &AppWindow) {
        self.correction_left_form(CorrectionForm::Documents);
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        {
            let data = &mut self.lock().documents;
            data.key.renew();
            data.rate.invalidate();
        }
        let documents = app.global::<Documents>();
        documents.set_date(today().into());
        documents.set_currency(base.into());
        documents.set_base_currency(base.into());
        documents.set_foreign(false);
        documents.set_rate("".into());
        documents.set_memo("".into());
        documents.set_contact_index(0);
        documents.set_payment_index(0);
        documents.set_cash(true);
        documents.set_account_index(0);
        documents.set_amount("".into());
        documents.set_amount_currency("".into());
        documents.set_due_date("".into());
        documents.set_lines(model(vec![blank_line()]));
        documents.set_errors(DocumentErrors::default());
        documents.set_correction_waiting(false);
    }

    /// The ids the form's drop-downs point at now.
    fn chosen(&self, app: &AppWindow) -> Chosen {
        let documents = app.global::<Documents>();
        let lines: Vec<DocumentLine> = documents.get_lines().iter().collect();
        let inner = self.lock();
        let data = &inner.documents;
        Chosen {
            contact: id_at(&data.contact_ids, documents.get_contact_index(), 1),
            account: id_at(&data.account_ids, documents.get_account_index(), 0),
            products: lines
                .iter()
                .map(|line| id_at(&data.product_ids, line.product_index, 1))
                .collect(),
            categories: lines
                .iter()
                .map(|line| id_at(&data.category_ids, line.category_index, 1))
                .collect(),
            taxes: lines
                .iter()
                .map(|line| tax_at(&data.taxes, line.tax_index))
                .collect(),
        }
    }

    /// Puts the loaded catalogs and documents on screen, translated into the current language,
    /// keeping what the form's drop-downs point at by id, then updates the preview and the
    /// return or discount being typed. A warning names what a typed form could not keep.
    pub(super) fn render_documents(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let documents = app.global::<Documents>();
        let chosen = self.chosen(app);
        let typed = self.document_typed(app);
        let vat_rates = self
            .lock()
            .session
            .as_ref()
            .map(|session| session.settings.vat_rates_bp.clone())
            .unwrap_or_default();
        let mut inner = self.lock();
        let data = &mut inner.documents;
        let Some(kind) = data.shown else {
            return;
        };
        data.taxes = TaxChoice::choices(&vat_rates);
        let products: Vec<&ProductDto> = data.products.iter().filter(|p| kind.takes(p)).collect();
        data.product_ids = products.iter().map(|product| product.id).collect();
        let mut product_names = vec![label("choose_product")];
        product_names.extend(products.iter().map(|product| product.name.as_str().into()));
        let serial_tracked: Vec<Uuid> = products
            .iter()
            .filter(|product| product.serial_tracked)
            .map(|product| product.id)
            .collect();
        let categories = expense_categories(&data.categories);
        data.category_ids = categories.iter().map(|category| category.id).collect();
        let mut category_names = vec![label("choose_category")];
        category_names.extend(categories.iter().map(|category| {
            SharedString::from(format!(
                "{} ({})",
                category.name,
                label(category.level.key())
            ))
        }));
        let contacts: Vec<&ContactDto> = data
            .contacts
            .iter()
            .filter(|c| kind.deals_with(c))
            .collect();
        data.contact_ids = contacts.iter().map(|contact| contact.id).collect();
        let mut contact_names = vec![label("no_contact")];
        contact_names.extend(contacts.iter().map(|contact| contact.name.as_str().into()));
        let accounts: Vec<&MoneyAccountDto> = data.accounts.iter().filter(|a| a.active).collect();
        data.account_ids = accounts.iter().map(|account| account.id).collect();
        let account_names: Vec<SharedString> = accounts
            .iter()
            .map(|account| format!("{} ({})", account.name, account.currency.code()).into())
            .collect();
        let tax_names: Vec<SharedString> = data
            .taxes
            .iter()
            .map(|tax| match tax {
                TaxChoice::Rate(bp) => format!("{}%", format_percent_bp(*bp)).into(),
                TaxChoice::Exempt => label("exempt"),
            })
            .collect();
        let recent: Vec<ModelRc<StandardListViewItem>> =
            operation_rows(&data.recent, &data.contacts)
                .into_iter()
                .map(|row| {
                    model(vec![
                        StandardListViewItem::from(SharedString::from(row.date)),
                        StandardListViewItem::from(SharedString::from(row.contact)),
                        StandardListViewItem::from(SharedString::from(row.currency)),
                        StandardListViewItem::from(SharedString::from(row.memo)),
                        StandardListViewItem::from(label(row.status_key)),
                    ])
                })
                .collect();
        let contact_index = index_of(&data.contact_ids, chosen.contact, 1);
        let account_index = index_of(&data.account_ids, chosen.account, 0);
        let product_indices: Vec<i32> = chosen
            .products
            .iter()
            .map(|id| index_of(&data.product_ids, *id, 1))
            .collect();
        let category_indices: Vec<i32> = chosen
            .categories
            .iter()
            .map(|id| index_of(&data.category_ids, *id, 1))
            .collect();
        let tax_indices: Vec<i32> = chosen
            .taxes
            .iter()
            .map(|tax| {
                tax.and_then(|tax| data.taxes.iter().position(|item| *item == tax))
                    .and_then(|index| i32::try_from(index).ok())
                    .unwrap_or(0)
            })
            .collect();
        let product_ids = data.product_ids.clone();
        let gone = |ids: &[Uuid], id: &Option<Uuid>| id.is_some_and(|id| !ids.contains(&id));
        let no_tax = |tax: &Option<TaxChoice>| tax.is_some_and(|tax| !data.taxes.contains(&tax));
        let account = gone(&data.account_ids, &chosen.account) && documents.get_cash();
        let changed: Vec<&str> = [
            ("contact", gone(&data.contact_ids, &chosen.contact)),
            ("account", account),
            (
                "product",
                chosen.products.iter().any(|id| gone(&data.product_ids, id)),
            ),
            (
                "category",
                chosen
                    .categories
                    .iter()
                    .any(|id| gone(&data.category_ids, id)),
            ),
            ("tax", chosen.taxes.iter().any(no_tax)),
        ]
        .into_iter()
        .filter_map(|(part, gone)| (typed && gone).then_some(part))
        .collect();
        drop(inner);

        documents.set_product_names(model(product_names));
        documents.set_category_names(model(category_names));
        documents.set_contact_names(model(contact_names));
        documents.set_account_names(model(account_names));
        documents.set_tax_names(model(tax_names));
        documents.set_payment_names(model(PAYMENT_KEYS.iter().map(|key| label(key)).collect()));
        documents.set_recent_rows(model(recent));
        documents.set_contact_index(contact_index);
        documents.set_account_index(account_index);
        let lines = documents.get_lines();
        for row in 0..lines.row_count() {
            if let Some(mut line) = lines.row_data(row) {
                line.product_index = product_indices.get(row).copied().unwrap_or(0);
                line.category_index = category_indices.get(row).copied().unwrap_or(0);
                line.tax_index = tax_indices.get(row).copied().unwrap_or(0);
                line.serial_tracked = id_at(&product_ids, line.product_index, 1)
                    .is_some_and(|id| serial_tracked.contains(&id));
                lines.set_row_data(row, line);
            }
        }
        self.refresh_preview(app);
        self.read_credit(app);
        self.render_credit(app);
        self.warn_form_changed(app, &changed);
    }

    /// The sale or purchase form on screen, if one is shown.
    fn read_document(&self, app: &AppWindow) -> Option<DocumentForm> {
        let documents = app.global::<Documents>();
        let rows: Vec<DocumentLine> = documents.get_lines().iter().collect();
        let inner = self.lock();
        let data = &inner.documents;
        let kind = data.shown.filter(|kind| *kind != DocumentKind::Expense)?;
        let fallback = data.taxes.first().copied().unwrap_or(TaxChoice::Exempt);
        let lines = rows
            .iter()
            .map(|row| LineForm {
                product_id: id_at(&data.product_ids, row.product_index, 1),
                quantity: row.quantity.as_str().into(),
                unit_price: row.unit_price.as_str().into(),
                tax: tax_at(&data.taxes, row.tax_index).unwrap_or(fallback),
                serials: if row.serial_tracked {
                    split_serials(&row.serials)
                } else {
                    Vec::new()
                },
            })
            .collect();
        Some(DocumentForm {
            kind,
            date: documents.get_date().into(),
            contact_id: id_at(&data.contact_ids, documents.get_contact_index(), 1),
            currency: documents.get_currency().into(),
            rate: documents.get_rate().into(),
            memo: documents.get_memo().into(),
            payment: read_payment(&documents, data),
            lines,
        })
    }

    /// The expense form on screen, if the expense screen is shown.
    fn read_expense(&self, app: &AppWindow) -> Option<ExpenseForm> {
        let documents = app.global::<Documents>();
        let rows: Vec<DocumentLine> = documents.get_lines().iter().collect();
        let inner = self.lock();
        let data = &inner.documents;
        data.shown.filter(|kind| *kind == DocumentKind::Expense)?;
        let fallback = data.taxes.first().copied().unwrap_or(TaxChoice::Exempt);
        let lines = rows
            .iter()
            .map(|row| ExpenseLineForm {
                category_id: id_at(&data.category_ids, row.category_index, 1),
                description: row.description.as_str().into(),
                subtotal: row.unit_price.as_str().into(),
                tax: tax_at(&data.taxes, row.tax_index).unwrap_or(fallback),
            })
            .collect();
        Some(ExpenseForm {
            date: documents.get_date().into(),
            contact_id: id_at(&data.contact_ids, documents.get_contact_index(), 1),
            currency: documents.get_currency().into(),
            rate: documents.get_rate().into(),
            memo: documents.get_memo().into(),
            payment: read_payment(&documents, data),
            lines,
        })
    }

    /// Shows the live totals, or a dash while the lines cannot be added up yet; whether the
    /// currency is a foreign one (which shows the rate); and the currency the amount paid is
    /// typed in, when the chosen money account is not in the document currency.
    fn refresh_preview(&self, app: &AppWindow) {
        let documents = app.global::<Documents>();
        let base = self.base_currency();
        let currency =
            Currency::parse(documents.get_currency().trim().to_uppercase().as_str()).ok();
        documents.set_foreign(currency.is_some() && currency != base);
        documents.set_cash(documents.get_payment_index() != 1);
        let account_currency = {
            let inner = self.lock();
            let data = &inner.documents;
            id_at(&data.account_ids, documents.get_account_index(), 0)
                .and_then(|id| data.accounts.iter().find(|account| account.id == id))
                .map(|account| account.currency)
        };
        let amount_currency = match (account_currency, currency) {
            (Some(account), Some(document)) if account != document => account.code(),
            _ => "",
        };
        documents.set_amount_currency(amount_currency.into());
        let totals = match self.read_expense(app) {
            Some(form) => form.totals().ok(),
            None => self.read_document(app).and_then(|form| form.totals().ok()),
        };
        let (subtotal, tax, total) = match totals.zip(currency) {
            Some((totals, currency)) => (
                format_amount(totals.subtotal, currency),
                format_amount(totals.tax, currency),
                format_amount(totals.total, currency),
            ),
            None => ("—".to_owned(), "—".to_owned(), "—".to_owned()),
        };
        documents.set_subtotal_text(subtotal.into());
        documents.set_tax_text(tax.into());
        documents.set_total_text(total.into());
    }

    /// A field of the document's header changed: the preview follows, and a new currency or
    /// date asks for a suggested rate.
    fn document_header_edited(&self, field: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        match field {
            "rate" => self.lock().documents.rate.typed(),
            "currency" | "date" => self.ask_for_rate(&app),
            _ => {}
        }
        self.refresh_preview(&app);
    }

    /// Asks for the suggested rate of the document's currency and date when it is a foreign
    /// currency and the user has not typed a rate. A suggestion that comes back after the
    /// currency, the date or the rate changed again is dropped ([`RateGuard`]).
    fn ask_for_rate(&self, app: &AppWindow) {
        let documents = app.global::<Documents>();
        let (request, kind) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            (data.rate.ask(), data.shown)
        };
        if request.clear_suggestion {
            documents.set_rate("".into());
        }
        let (Some(base), Some(kind)) = (self.base_currency(), kind) else {
            return;
        };
        let code = documents.get_currency().trim().to_uppercase();
        let Ok(currency) = Currency::parse(&code) else {
            return;
        };
        let date = NaiveDate::parse_from_str(documents.get_date().trim(), "%Y-%m-%d");
        let (Ok(date), true) = (date, currency != base) else {
            return;
        };
        if !documents.get_rate().trim().is_empty() {
            return;
        }
        let Some((client, _, shell)) = self.signed_in() else {
            return;
        };
        let this = self.clone();
        self.bridge.spawn_ui(
            async move { suggest_rate(&client, currency.code(), date).await },
            move |rate| {
                let Some(rate) = rate else {
                    return;
                };
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| {
                    let documents = app.global::<Documents>();
                    let field = documents.get_rate();
                    let accepted = {
                        let mut inner = this.lock();
                        let data = &mut inner.documents;
                        data.shown == Some(kind) && data.rate.accept(request.ticket, &field)
                    };
                    if accepted {
                        documents.set_rate(rate.into());
                    }
                });
            },
        );
    }

    fn add_document_line(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let documents = app.global::<Documents>();
        let mut lines: Vec<DocumentLine> = documents.get_lines().iter().collect();
        if lines.len() >= MAX_LINES {
            return;
        }
        lines.push(blank_line());
        documents.set_lines(model(lines));
        self.refresh_preview(&app);
    }

    fn remove_document_line(&self, row: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let documents = app.global::<Documents>();
        let mut lines: Vec<DocumentLine> = documents.get_lines().iter().collect();
        let Some(row) = usize::try_from(row).ok().filter(|row| *row < lines.len()) else {
            return;
        };
        lines.remove(row);
        if lines.is_empty() {
            lines.push(blank_line());
        }
        documents.set_lines(model(lines));
        self.refresh_preview(&app);
    }

    /// The user typed `text` in `field` (`quantity`, `unit_price`, `description` or `serials`)
    /// of line `row`.
    fn edit_document_line(&self, row: i32, field: &str, text: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Documents>().get_lines();
        let Some((row, mut line)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, lines.row_data(row)?)))
        else {
            return;
        };
        match field {
            "quantity" => {
                line.quantity = text.into();
                line.quantity_error = "".into();
            }
            "unit_price" => {
                line.unit_price = text.into();
                line.unit_price_error = "".into();
            }
            "description" => {
                line.description = text.into();
                line.description_error = "".into();
            }
            "serials" => {
                line.serials = text.into();
                line.serials_error = "".into();
            }
            _ => return,
        }
        lines.set_row_data(row, line);
        self.refresh_preview(&app);
    }

    /// The user picked entry `index` of the `product`, `category` or `tax` drop-down of line
    /// `row`.
    fn choose_document_line(&self, row: i32, field: &str, index: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Documents>().get_lines();
        let Some((row, mut line)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, lines.row_data(row)?)))
        else {
            return;
        };
        match field {
            "product" => {
                let tracked = {
                    let inner = self.lock();
                    let data = &inner.documents;
                    id_at(&data.product_ids, index, 1)
                        .and_then(|id| data.products.iter().find(|product| product.id == id))
                        .is_some_and(|product| product.serial_tracked)
                };
                line.product_index = index;
                line.serial_tracked = tracked;
                line.product_error = "".into();
                if !tracked {
                    line.serials = "".into();
                    line.serials_error = "".into();
                }
            }
            "category" => {
                line.category_index = index;
                line.category_error = "".into();
            }
            "tax" => line.tax_index = index,
            _ => return,
        }
        lines.set_row_data(row, line);
        self.refresh_preview(&app);
    }

    /// Shows `errors` on the header fields and on each line.
    fn show_document_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let documents = app.global::<Documents>();
        documents.set_errors(document_errors(errors));
        let lines = documents.get_lines();
        for row in 0..lines.row_count() {
            let Some(mut line) = lines.row_data(row) else {
                continue;
            };
            let get = |field: &str| errors.get(&line_key(row, field));
            line.product_error = get("product_id").unwrap_or_default().into();
            line.category_error = get("category_id").unwrap_or_default().into();
            line.description_error = get("description").unwrap_or_default().into();
            line.quantity_error = get("quantity").unwrap_or_default().into();
            line.unit_price_error = get("unit_price")
                .or_else(|| get("subtotal"))
                .unwrap_or_default()
                .into();
            line.serials_error = get("serials").unwrap_or_default().into();
            lines.set_row_data(row, line);
        }
    }

    /// Shows the warnings of a posted operation.
    fn show_warnings(&self, app: &AppWindow, warnings: &[Warning]) {
        let notes = {
            let inner = self.lock();
            let data = &inner.documents;
            warning_notes(warnings, &data.products, &data.accounts)
        };
        app.set_warnings(model(
            notes
                .into_iter()
                .map(|note| PostedWarning {
                    code: note.code.into(),
                    detail: note.detail.into(),
                    topic: note.help_topic.into(),
                })
                .collect(),
        ));
    }

    /// Records the document on the form. `busy` is set before anything is sent and checked
    /// first, so a second click while the first post runs sends nothing. Once recorded, its
    /// warnings are shown, a new document starts and the list is reloaded. A refusal that comes
    /// back after the user left the screen is shown as a toast. When the server did not say
    /// whether it recorded the document, the form stays as it was, with its key: posting it again
    /// never records it twice.
    fn post_document(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(base) = self.base_currency() else {
            return;
        };
        let Some(draft) = self.read_draft(&app) else {
            return;
        };
        let kind = match &draft {
            Draft::Document(form) => form.kind,
            Draft::Expense(_) => DocumentKind::Expense,
        };
        let (key, products, accounts) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            (
                data.key.send(),
                data.products.iter().filter_map(copy).collect::<Vec<_>>(),
                data.accounts.iter().filter_map(copy).collect::<Vec<_>>(),
            )
        };
        self.show_document_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let posted = match &draft {
                    Draft::Document(form) => {
                        post_document(&client, key, form, base, &products, &accounts).await
                    }
                    Draft::Expense(form) => post_expense(&client, key, form, base, &accounts).await,
                };
                match posted {
                    Ok(posted) => Ok(posted),
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result: Result<PostedDocument, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let (still_shown, kept) = {
                    let data = &mut this.lock().documents;
                    (data.key.is(key), data.document_key(key).is_some())
                };
                let on_screen = still_shown && Self::kind_on_screen(&app) == Some(kind);
                match result {
                    Ok(posted) => {
                        this.show_warnings(&app, &posted.warnings);
                        this.lock().documents.drop_recorded(key);
                        if still_shown {
                            this.new_document(&app);
                            this.render_documents(&app);
                            if on_screen {
                                this.open_documents(&app.get_current_screen());
                            }
                        }
                    }
                    Err(Err(errors)) => {
                        let errors = this.document_answered(key, |key| key.refused(errors));
                        if still_shown {
                            this.show_document_errors(&app, &errors);
                        }
                        if !on_screen {
                            let kept = kept.then(|| kind.screen());
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        let errors = this.document_answered(key, FormKey::failed);
                        if still_shown {
                            this.show_document_errors(&app, &errors);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// Tells the document sent with `sent`, on the form or parked, how it went; one that is gone
    /// has nothing left to keep.
    fn document_answered(
        &self,
        sent: DraftKey,
        answer: impl FnOnce(&mut FormKey) -> FormErrors,
    ) -> FormErrors {
        match self.lock().documents.document_key(sent) {
            Some(key) => answer(key),
            None => answer(&mut FormKey::default()),
        }
    }

    /// [`Controller::document_answered`] for a return or a discount.
    fn credit_answered(
        &self,
        sent: DraftKey,
        answer: impl FnOnce(&mut FormKey) -> FormErrors,
    ) -> FormErrors {
        match self.lock().documents.sent_credit_key(sent) {
            Some(key) => answer(key),
            None => answer(&mut FormKey::default()),
        }
    }

    /// The user highlighted row `row` of the latest documents (`-1`: none).
    fn select_recent(&self, row: i32) {
        let selected = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            data.selected = usize::try_from(row)
                .ok()
                .and_then(|row| data.recent_ids.get(row).copied());
            data.selected.is_some()
        };
        self.with_window(|app| app.global::<Documents>().set_row_selected(selected));
    }

    /// Opens a `return` or a `discount` against the highlighted sale or purchase, prefilled from
    /// it and dated today, or as it was left if it may be recorded.
    fn start_credit(&self, mode: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, ui_mode, shell)) = self.signed_in() else {
            return;
        };
        let (kind, selected, generation, products) = {
            let inner = self.lock();
            let data = &inner.documents;
            (
                data.shown,
                data.selected,
                data.generation,
                data.products.iter().filter_map(copy).collect::<Vec<_>>(),
            )
        };
        let (Some(kind), Some(operation_id)) = (kind, selected) else {
            return;
        };
        if kind == DocumentKind::Expense {
            return;
        }
        let unanswered = {
            let kept = &mut self.lock().documents.unanswered;
            kept.iter()
                .position(|(credit, _)| credit.source() == operation_id && credit.mode() == mode)
                .map(|index| kept.remove(index))
        };
        if let Some((credit, key)) = unanswered {
            self.put_credit(&app, credit, key);
            return;
        }
        let returning = mode == "return";
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let date = today();
                let credit = if returning {
                    prefill_return(&client, operation_id, &products, &date)
                        .await
                        .map(Credit::Return)
                } else {
                    prefill_discount(&client, operation_id, &date)
                        .await
                        .map(Credit::Discount)
                };
                credit.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &ui_mode)
                })
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                match result {
                    Ok(credit) => {
                        // Dropped when the screen was left, reloaded or another row was
                        // highlighted while it loaded: it is no longer what the user asked for.
                        let current = {
                            let inner = this.lock();
                            let data = &inner.documents;
                            data.shown == Some(kind)
                                && data.generation == generation
                                && data.selected == Some(operation_id)
                        };
                        let on_screen = current && Self::kind_on_screen(&app) == Some(kind);
                        if on_screen && credit.source_kind() == kind {
                            this.put_credit(&app, credit, FormKey::default());
                        }
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Puts the return or discount being typed on its form, with the refund drop-down built
    /// anew (translated, keeping the chosen account by id).
    fn render_credit(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let credits = app.global::<Credits>();
        let mut inner = self.lock();
        let data = &mut inner.documents;
        let Some(credit) = data.credit.clone() else {
            drop(inner);
            close_credit(app);
            return;
        };
        let (mode, currency, source_date, contact_id, date, memo, refund) = match &credit {
            Credit::Return(form) => (
                "return",
                form.currency.clone(),
                form.source_date,
                form.source_contact_id,
                form.date.clone(),
                form.memo.clone(),
                form.refund_account_id,
            ),
            Credit::Discount(form) => (
                "discount",
                form.currency.clone(),
                form.source_date,
                form.source_contact_id,
                form.date.clone(),
                form.memo.clone(),
                form.refund_account_id,
            ),
        };
        let refunds: Vec<&MoneyAccountDto> = data
            .accounts
            .iter()
            .filter(|account| account.active && account.currency.code() == currency)
            .collect();
        data.refund_ids = refunds.iter().map(|account| account.id).collect();
        let mut refund_names = vec![messages.invoke_label_text("no_refund_account".into())];
        refund_names.extend(
            refunds
                .iter()
                .map(|account| SharedString::from(account.name.as_str())),
        );
        let refund_index = index_of(&data.refund_ids, refund, 1);
        let refund_gone = refund.is_some() && refund_index == 0;
        let errors = data.credit_key.mark(FormErrors::default());
        let contact = contact_name(&data.contacts, contact_id);
        let money = Currency::parse(&currency).ok();
        let lines: Vec<CreditLine> = match &credit {
            Credit::Return(form) => form
                .lines
                .iter()
                .map(|line| CreditLine {
                    description: line.description.as_str().into(),
                    sold: line.sold.to_string().into(),
                    returnable: line.returnable.to_string().into(),
                    amount: line.quantity.as_str().into(),
                    serials: line.serials.join(", ").into(),
                    serial_tracked: line.serial_tracked,
                    ..CreditLine::default()
                })
                .collect(),
            Credit::Discount(form) => form
                .lines
                .iter()
                .map(|line| CreditLine {
                    description: line.description.as_str().into(),
                    subtotal: money
                        .map(|money| format_amount(line.source_subtotal, money))
                        .unwrap_or_default()
                        .into(),
                    amount: line.subtotal.as_str().into(),
                    ..CreditLine::default()
                })
                .collect(),
        };
        drop(inner);
        credits.set_source_date(source_date.to_string().into());
        credits.set_source_contact(contact.into());
        credits.set_currency(currency.into());
        credits.set_date(date.into());
        credits.set_memo(memo.into());
        credits.set_refund_names(model(refund_names));
        credits.set_refund_index(refund_index);
        credits.set_lines(model(lines));
        credits.set_errors(credit_errors(&errors));
        credits.set_mode(mode.into());
        if refund_gone {
            self.warn_form_changed(app, &["account"]);
        }
    }

    /// Reads what the user typed on the return or discount form back into it.
    fn read_credit(&self, app: &AppWindow) {
        let credits = app.global::<Credits>();
        if credits.get_mode().is_empty() {
            return;
        }
        let rows: Vec<CreditLine> = credits.get_lines().iter().collect();
        let mut inner = self.lock();
        let data = &mut inner.documents;
        let refund = id_at(&data.refund_ids, credits.get_refund_index(), 1);
        match &mut data.credit {
            Some(Credit::Return(form)) => {
                form.date = credits.get_date().into();
                form.memo = credits.get_memo().into();
                form.refund_account_id = refund;
                for (line, row) in form.lines.iter_mut().zip(&rows) {
                    line.quantity = row.amount.as_str().into();
                    line.serials = if line.serial_tracked {
                        split_serials(&row.serials)
                    } else {
                        Vec::new()
                    };
                }
            }
            Some(Credit::Discount(form)) => {
                form.date = credits.get_date().into();
                form.memo = credits.get_memo().into();
                form.refund_account_id = refund;
                for (line, row) in form.lines.iter_mut().zip(&rows) {
                    line.subtotal = row.amount.as_str().into();
                }
            }
            None => {}
        }
    }

    /// The user typed `text` in `field` (`amount` or `serials`) of line `row` of the return or
    /// discount.
    fn edit_credit_line(&self, row: i32, field: &str, text: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Credits>().get_lines();
        let Some((row, mut line)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, lines.row_data(row)?)))
        else {
            return;
        };
        match field {
            "amount" => {
                line.amount = text.into();
                line.amount_error = "".into();
            }
            "serials" => {
                line.serials = text.into();
                line.serials_error = "".into();
            }
            _ => return,
        }
        lines.set_row_data(row, line);
    }

    /// Shows `errors` on the return or discount form.
    fn show_credit_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let credits = app.global::<Credits>();
        credits.set_errors(credit_errors(errors));
        let lines = credits.get_lines();
        for row in 0..lines.row_count() {
            let Some(mut line) = lines.row_data(row) else {
                continue;
            };
            let get = |field: &str| errors.get(&line_key(row, field));
            line.amount_error = get("quantity")
                .or_else(|| get("subtotal"))
                .unwrap_or_default()
                .into();
            line.serials_error = get("serials").unwrap_or_default().into();
            lines.set_row_data(row, line);
        }
    }

    /// Records the return or discount on the form, like [`Controller::post_document`]: once
    /// recorded its warnings are shown, the form closes and the list is reloaded.
    fn post_credit(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        self.read_credit(&app);
        let (credit, key) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            let Some(credit) = data.credit.clone() else {
                return;
            };
            (credit, data.credit_key.send())
        };
        let kind = credit.source_kind();
        self.show_credit_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let posted = match &credit {
                    Credit::Return(form) => post_return(&client, key, form).await,
                    Credit::Discount(form) => post_discount(&client, key, form).await,
                };
                match posted {
                    Ok(posted) => Ok(posted),
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result: Result<PostedDocument, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let (still_open, kept) = {
                    let data = &mut this.lock().documents;
                    (
                        data.credit.is_some() && data.credit_key.is(key),
                        data.sent_credit_key(key).is_some(),
                    )
                };
                let on_screen = still_open && Self::kind_on_screen(&app) == Some(kind);
                match result {
                    Ok(posted) => {
                        this.show_warnings(&app, &posted.warnings);
                        this.lock().documents.drop_recorded(key);
                        if still_open {
                            this.lock().documents.credit = None;
                            close_credit(&app);
                        }
                        if on_screen {
                            this.open_documents(&app.get_current_screen());
                        }
                    }
                    Err(Err(errors)) => {
                        let errors = this.credit_answered(key, |key| key.refused(errors));
                        if still_open {
                            this.show_credit_errors(&app, &errors);
                        }
                        if !on_screen {
                            let kept = kept.then(|| kind.screen());
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        let errors = this.credit_answered(key, FormKey::failed);
                        if still_open {
                            this.show_credit_errors(&app, &errors);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }
}

/// How the document on the form is settled.
fn read_payment(documents: &Documents<'_>, data: &DocumentData) -> PaymentForm {
    if documents.get_cash() {
        PaymentForm::Cash {
            money_account_id: id_at(&data.account_ids, documents.get_account_index(), 0),
            amount: documents.get_amount().into(),
        }
    } else {
        PaymentForm::Credit {
            due_date: documents.get_due_date().into(),
        }
    }
}

/// Takes the return or discount form off the screen.
fn close_credit(app: &AppWindow) {
    let credits = app.global::<Credits>();
    credits.set_mode("".into());
    credits.set_lines(ModelRc::default());
    credits.set_refund_names(ModelRc::default());
    credits.set_errors(CreditErrors::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_split_on_commas_and_lines() {
        assert_eq!(
            split_serials(" SN-1, SN-2\nSN-3;;  "),
            vec!["SN-1", "SN-2", "SN-3"]
        );
        assert!(split_serials("  ").is_empty());
    }

    #[test]
    fn drop_down_indices_map_to_ids() {
        let ids = [Uuid::now_v7(), Uuid::now_v7()];
        assert_eq!(id_at(&ids, 0, 1), None);
        assert_eq!(id_at(&ids, 2, 1), Some(ids[1]));
        assert_eq!(id_at(&ids, 3, 1), None);
        assert_eq!(id_at(&ids, -1, 0), None);
        assert_eq!(index_of(&ids, Some(ids[1]), 1), 2);
        assert_eq!(index_of(&ids, Some(Uuid::now_v7()), 1), 0);
        assert_eq!(index_of(&ids, None, 0), 0);
    }
}
