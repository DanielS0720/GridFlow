//! Sales and purchases: the document form, its live totals (computed with the same rule as the
//! API, so the preview always equals what gets recorded), the checks made before anything is
//! sent, the API's answer shown on the right field or line, the warnings of a posted document and
//! the list of the latest documents of the screen.

use std::collections::HashSet;

use chrono::NaiveDate;
use gridflow_api::ops::purchase::{PurchaseLine, PurchaseRequest};
use gridflow_api::ops::sale::{SaleLine, SaleRequest};
use gridflow_api::ops::{PaymentTerms, Warning};
use gridflow_api::routes::contacts::ContactDto;
use gridflow_api::routes::exchange_rates::SuggestedRateQuery;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::operations::{OperationDto, OperationsQuery};
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{
    Currency, ExchangeRate, Money, Quantity, Sign, TaxLine, TaxTreatment, format_amount,
    format_percent_bp,
};
use gridflow_store::{ContactKind, OperationKind, ProductKind};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem, VecModel};
use uuid::Uuid;

use super::catalogs::copy;
use super::startup::FormErrors;
use super::{Controller, Screen, UiError, parse_money, resolve_error};
use crate::help::HelpTopic;
use crate::{AppWindow, DocumentErrors, DocumentLine, Documents, Messages, PostedWarning};

/// The most lines a document takes (the API's limit).
const MAX_LINES: usize = 200;
/// The longest memo the API takes.
const MAX_MEMO_CHARS: usize = 500;
/// The longest serial number the API takes.
const MAX_SERIAL_CHARS: usize = 64;
/// Thousandths in one unit of a quantity.
const UNIT_MILLI: i64 = 1_000;
/// How many of the latest documents the screen lists.
pub const RECENT_LIMIT: u32 = 20;
/// The `Messages.label-text` keys of the ways to pay, in the order of the payment drop-down.
const PAYMENT_KEYS: [&str; 2] = ["paid_now", "on_credit"];

/// What a document records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentKind {
    Sale,
    Purchase,
}

impl DocumentKind {
    /// The document recorded on `screen`, if it records one.
    pub fn of(screen: Screen) -> Option<DocumentKind> {
        match screen {
            Screen::Sales => Some(DocumentKind::Sale),
            Screen::Purchases => Some(DocumentKind::Purchase),
            _ => None,
        }
    }

    /// The operations this document creates.
    pub fn operation_kind(self) -> OperationKind {
        match self {
            DocumentKind::Sale => OperationKind::Sale,
            DocumentKind::Purchase => OperationKind::Purchase,
        }
    }

    /// Whether a line can take `product`: an active one; a purchase never takes a service.
    fn takes(self, product: &ProductDto) -> bool {
        product.active && (self == DocumentKind::Sale || product.kind != ProductKind::Service)
    }

    /// Whether the document can name `contact`: an active customer for a sale, an active
    /// supplier for a purchase.
    fn deals_with(self, contact: &ContactDto) -> bool {
        let kind = match self {
            DocumentKind::Sale => ContactKind::Customer,
            DocumentKind::Purchase => ContactKind::Supplier,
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
    /// Paid now from a money account. A blank amount means the document total; it is only
    /// needed when the account is in the base currency and the document is not.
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
    date: NaiveDate,
    contact_id: Option<Uuid>,
    currency: String,
    rate: Option<String>,
    memo: Option<String>,
    payment: PaymentTerms,
    lines: Vec<CheckedLine>,
}

fn line_key(index: usize, field: &str) -> String {
    format!("lines[{index}].{field}")
}

/// A date typed as `YYYY-MM-DD`; blank is `None` (and `required` when `required` is set).
fn date_field(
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

/// A quantity typed as plain digits with up to 3 decimals, greater than zero.
fn parse_quantity(text: &str) -> Result<Quantity, &'static str> {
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
fn clean_serials(serials: &[String]) -> Vec<String> {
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

impl DocumentForm {
    /// The document currency, or its error under `currency`.
    fn currency_of(&self, errors: &mut FormErrors) -> Option<Currency> {
        let code = self.currency.trim().to_uppercase();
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

    fn line_count(&self, errors: &mut FormErrors) {
        if self.lines.is_empty() {
            errors.add("lines", "no_lines");
        } else if self.lines.len() > MAX_LINES {
            errors.add("lines", "too_many_lines");
        }
    }

    /// The live preview: subtotal, tax and total, each line split with
    /// [`TaxLine::from_subtotal`] exactly as the API does, then added up. Only the currency, the
    /// quantities and the prices are read.
    pub fn totals(&self) -> Result<DocumentTotals, FormErrors> {
        let mut errors = FormErrors::default();
        let currency = self.currency_of(&mut errors);
        self.line_count(&mut errors);
        let mut totals = DocumentTotals::default();
        for (index, line) in self.lines.iter().enumerate() {
            let Some((_, _, subtotal)) = self.line_amounts(&mut errors, index, currency) else {
                continue;
            };
            let Some(currency) = currency else {
                continue;
            };
            let sum = TaxLine::from_subtotal(Money::new(subtotal, currency), line.tax.treatment())
                .ok()
                .and_then(|split| {
                    Some(DocumentTotals {
                        subtotal: totals.subtotal.checked_add(split.subtotal.minor)?,
                        tax: totals.tax.checked_add(split.tax.minor)?,
                        total: totals.total.checked_add(split.total.minor)?,
                    })
                });
            match sum {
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

    fn payment_terms(
        &self,
        errors: &mut FormErrors,
        date: Option<NaiveDate>,
        currency: Option<Currency>,
        base: Currency,
    ) -> Option<PaymentTerms> {
        match &self.payment {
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
                // The amount is in the account's currency, which is the document's or the base
                // one; it is only needed for the base one when the document is foreign.
                let amount = if amount.trim().is_empty() {
                    None
                } else {
                    let currency = match currency {
                        Some(currency) if currency != base => base,
                        Some(currency) => currency,
                        None => base,
                    };
                    parse_money(amount, currency, Sign::Positive)
                        .map_err(|code| errors.add("payment.amount", code))
                        .ok()
                };
                Some(PaymentTerms::Cash {
                    money_account_id: (*money_account_id)?,
                    amount,
                })
            }
        }
    }

    /// Every check that needs no stored data, in the base currency `base`.
    fn check(&self, base: Currency) -> Result<Checked, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let currency = self.currency_of(&mut errors);
        let rate = match currency {
            Some(currency) if currency != base => {
                let text = self.rate.trim();
                if text.is_empty() {
                    errors.add("rate", "required");
                } else if ExchangeRate::parse(text).is_err() {
                    errors.add("rate", "invalid_rate");
                }
                Some(text.to_owned())
            }
            _ => None,
        };
        let memo = self.memo.trim();
        if memo.chars().count() > MAX_MEMO_CHARS {
            errors.add("memo", "memo_too_long");
        } else if memo.chars().any(char::is_control) {
            errors.add("memo", "invalid_characters");
        }
        let payment = self.payment_terms(&mut errors, date, currency, base);
        self.line_count(&mut errors);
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
        let (Some(date), Some(currency), Some(payment)) = (date, currency, payment) else {
            return Err(errors);
        };
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Checked {
            date,
            contact_id: self.contact_id,
            currency: currency.code().to_owned(),
            rate,
            memo: (!memo.is_empty()).then(|| memo.to_owned()),
            payment,
            lines,
        })
    }

    /// The sale request, or the fields to fix. Amounts are read in the document currency; the
    /// rate is required for a foreign currency and left out for the base currency `base`.
    pub fn to_sale(&self, base: Currency) -> Result<SaleRequest, FormErrors> {
        let checked = self.check(base)?;
        Ok(SaleRequest {
            date: checked.date,
            contact_id: checked.contact_id,
            currency: checked.currency,
            rate: checked.rate,
            memo: checked.memo,
            payment: checked.payment,
            lines: checked
                .lines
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
    pub fn to_purchase(&self, base: Currency) -> Result<PurchaseRequest, FormErrors> {
        let checked = self.check(base)?;
        Ok(PurchaseRequest {
            date: checked.date,
            contact_id: checked.contact_id,
            currency: checked.currency,
            rate: checked.rate,
            memo: checked.memo,
            payment: checked.payment,
            lines: checked
                .lines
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

    /// The serial number rules of each line against its product: a product that is not tracked
    /// by serial number takes none; a tracked one takes whole quantities and exactly one serial
    /// number per unit, never repeated for the same product.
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
            let serials = clean_serials(&line.serials);
            if serials
                .iter()
                .any(|serial| serial.chars().count() > MAX_SERIAL_CHARS)
            {
                errors.add(line_key(index, "serials"), "serial_too_long");
            }
            if !product.serial_tracked {
                if !serials.is_empty() {
                    errors.add(line_key(index, "serials"), "no_serials");
                }
                continue;
            }
            let Ok(quantity) = parse_quantity(&line.quantity) else {
                continue;
            };
            if !quantity.is_whole() {
                errors.add(line_key(index, "quantity"), "whole_quantity");
                continue;
            }
            if i64::try_from(serials.len()).ok() != Some(quantity.milli() / UNIT_MILLI) {
                errors.add(line_key(index, "serials"), "serial_count");
            }
            for serial in serials {
                if !seen.insert((product.id, serial)) {
                    errors.add(line_key(index, "serials"), "serial_repeated");
                }
            }
        }
        errors
    }
}

/// A document the API recorded.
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
    /// message under `form_detail`, and on the line or field it names when it names one.
    Invalid(FormErrors),
    /// Any other failure; show it through [`super::handle_error`].
    Failed(ClientError),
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

/// Checks and records `form`; `base` is the base currency and `products` the catalog, for the
/// serial number rules and to find the line an API error names.
pub async fn post_document(
    client: &ApiClient,
    form: &DocumentForm,
    base: Currency,
    products: &[ProductDto],
) -> Result<PostedDocument, PostError> {
    let errors = form.check_products(products);
    let response = match form.kind {
        DocumentKind::Sale => {
            let request = checked_request(form.to_sale(base), errors)?;
            client.sale(&request).await
        }
        DocumentKind::Purchase => {
            let request = checked_request(form.to_purchase(base), errors)?;
            client.purchase(&request).await
        }
    };
    response
        .map(PostedDocument::from)
        .map_err(|error| api_error(error, form, products))
}

/// An API refusal shown on the form: on the line whose product ran out of stock or whose serial
/// number was refused, on the date of a closed period, and always as the form's message.
fn api_error(error: ClientError, form: &DocumentForm, products: &[ProductDto]) -> PostError {
    let ClientError::Api {
        status: 409 | 422,
        code,
        message,
    } = &error
    else {
        return PostError::Failed(error);
    };
    let mut errors = FormErrors::default();
    let line = match code.as_str() {
        "insufficient_stock" | "insufficient_stock_at_date" => form.lines.iter().position(|line| {
            let name = line
                .product_id
                .and_then(|id| products.iter().find(|product| product.id == id))
                .map(|product| product.name.as_str());
            name.is_some_and(|name| {
                message.starts_with(&format!("insufficient stock for {name}: "))
                    || message.starts_with(&format!("insufficient stock for {name} on "))
            })
        }),
        "serial_taken" | "serial_unavailable" | "serial_unavailable_at_date" => {
            form.lines.iter().position(|line| {
                clean_serials(&line.serials)
                    .iter()
                    .any(|serial| message.contains(&format!("serial {serial} ")))
            })
        }
        _ => None,
    };
    match (code.as_str(), line) {
        ("insufficient_stock" | "insufficient_stock_at_date", Some(index)) => {
            errors.add(line_key(index, "quantity"), code);
        }
        (_, Some(index)) => errors.add(line_key(index, "serials"), code),
        ("period_closed", None) => errors.add("date", code),
        _ => {}
    }
    errors.add("form", code);
    errors.add("form_detail", message);
    PostError::Invalid(errors)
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
            contact: operation
                .contact_id
                .and_then(|id| contacts.iter().find(|contact| contact.id == id))
                .map(|contact| contact.name.clone())
                .unwrap_or_default(),
            currency: operation.currency.clone(),
            memo: operation.memo.clone(),
            status_key: operation.status.key(),
        })
        .collect()
}

/// What the sale and purchase screens loaded, and how their drop-downs map to ids.
#[derive(Debug, Default)]
pub(super) struct DocumentData {
    /// The document on screen; the lists below are empty until its first load ends.
    shown: Option<DocumentKind>,
    products: Vec<ProductDto>,
    contacts: Vec<ContactDto>,
    accounts: Vec<MoneyAccountDto>,
    recent: Vec<OperationDto>,
    /// The ids behind the product and contact drop-downs after their first entry ("Choose a
    /// product", "No contact"), and behind the money account drop-down, in order.
    product_ids: Vec<Uuid>,
    contact_ids: Vec<Uuid>,
    account_ids: Vec<Uuid>,
    /// The VAT choices of a line's drop-down, in order.
    taxes: Vec<TaxChoice>,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
    /// Counts changes of the currency, the date and the rate; a suggested rate asked for before
    /// the last one is dropped, so it never overwrites what the user typed.
    rate_epoch: u64,
    /// The rate field holds a suggestion the user has not changed.
    rate_suggested: bool,
}

/// What the form's drop-downs point at, by id, so it survives a reload or a language change.
struct Chosen {
    contact: Option<Uuid>,
    account: Option<Uuid>,
    products: Vec<Option<Uuid>>,
    taxes: Vec<Option<TaxChoice>>,
}

/// The id at drop-down `index`, whose first `offset` entries have none.
fn id_at(ids: &[Uuid], index: i32, offset: usize) -> Option<Uuid> {
    usize::try_from(index)
        .ok()
        .and_then(|index| index.checked_sub(offset))
        .and_then(|index| ids.get(index).copied())
}

/// The drop-down index of `id`, whose first `offset` entries have none; the first entry when it
/// is not offered.
fn index_of(ids: &[Uuid], id: Option<Uuid>, offset: usize) -> i32 {
    id.and_then(|id| ids.iter().position(|item| *item == id))
        .and_then(|index| i32::try_from(index + offset).ok())
        .unwrap_or(0)
}

fn tax_at(taxes: &[TaxChoice], index: i32) -> Option<TaxChoice> {
    usize::try_from(index)
        .ok()
        .and_then(|index| taxes.get(index).copied())
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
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

/// Today on this computer, `YYYY-MM-DD`.
fn today() -> String {
    chrono::Local::now().date_naive().to_string()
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
        });
    }

    /// The base currency of the session, if someone is signed in.
    fn base_currency(&self) -> Option<Currency> {
        self.lock()
            .session
            .as_ref()
            .map(|session| session.settings.base_currency)
    }

    /// The shell opened the screen `key`: a sale or purchase screen loads its catalogs and its
    /// latest documents. Opening the other one starts a new document; coming back to the same one
    /// keeps the document being typed.
    pub(super) fn open_documents(&self, key: &str) {
        let Some(kind) = Screen::from_key(key).and_then(DocumentKind::of) else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (generation, switching) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            data.generation += 1;
            let switching = data.shown != Some(kind);
            if switching {
                *data = DocumentData {
                    shown: Some(kind),
                    generation: data.generation,
                    rate_epoch: data.rate_epoch,
                    ..DocumentData::default()
                };
            }
            (data.generation, switching)
        };
        if switching {
            self.with_window(|app| {
                self.new_document(app);
                self.render_documents(app);
            });
        }
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let loaded = tokio::try_join!(
                    client.products(),
                    client.contacts(),
                    client.money_accounts(),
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
                    Ok((products, contacts, accounts, recent)) => {
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.documents;
                            data.products = products.products;
                            data.contacts = contacts.contacts;
                            data.accounts = accounts.money_accounts;
                            data.recent = recent;
                        }
                        this.with_window(|app| this.render_documents(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Another screen opened: loads and rate suggestions still running are dropped.
    pub(super) fn leave_documents(&self) {
        let mut inner = self.lock();
        inner.documents.generation += 1;
        inner.documents.rate_epoch += 1;
    }

    /// Empties the sale and purchase screens: after a sign-out.
    pub(super) fn reset_documents(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &inner.documents;
            let (generation, rate_epoch) = (data.generation + 1, data.rate_epoch + 1);
            inner.documents = DocumentData {
                generation,
                rate_epoch,
                ..DocumentData::default()
            };
        }
        let documents = app.global::<Documents>();
        documents.set_product_names(ModelRc::default());
        documents.set_contact_names(ModelRc::default());
        documents.set_account_names(ModelRc::default());
        documents.set_tax_names(ModelRc::default());
        documents.set_payment_names(ModelRc::default());
        documents.set_recent_rows(ModelRc::default());
        documents.set_lines(ModelRc::default());
        documents.set_errors(DocumentErrors::default());
        app.set_warnings(ModelRc::default());
    }

    /// Puts a new, empty document on the form: today, in the base currency, paid now, one line.
    fn new_document(&self, app: &AppWindow) {
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        {
            let mut inner = self.lock();
            inner.documents.rate_epoch += 1;
            inner.documents.rate_suggested = false;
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
        documents.set_due_date("".into());
        documents.set_lines(model(vec![blank_line()]));
        documents.set_errors(DocumentErrors::default());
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
            taxes: lines
                .iter()
                .map(|line| tax_at(&data.taxes, line.tax_index))
                .collect(),
        }
    }

    /// Puts the loaded catalogs and documents on screen, translated into the current language,
    /// keeping what the form's drop-downs point at by id, then updates the preview.
    pub(super) fn render_documents(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let documents = app.global::<Documents>();
        let chosen = self.chosen(app);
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
        drop(inner);

        documents.set_product_names(model(product_names));
        documents.set_contact_names(model(contact_names));
        documents.set_account_names(model(account_names));
        documents.set_tax_names(model(tax_names));
        documents.set_payment_names(model(PAYMENT_KEYS.iter().map(|key| label(key)).collect()));
        documents.set_recent_rows(model(recent));
        documents.set_contact_index(contact_index);
        documents.set_account_index(account_index);
        let lines = documents.get_lines();
        for (row, (product_index, tax_index)) in
            product_indices.into_iter().zip(tax_indices).enumerate()
        {
            if let Some(mut line) = lines.row_data(row) {
                line.product_index = product_index;
                line.tax_index = tax_index;
                line.serial_tracked = id_at(&product_ids, product_index, 1)
                    .is_some_and(|id| serial_tracked.contains(&id));
                lines.set_row_data(row, line);
            }
        }
        self.refresh_preview(app);
    }

    /// The form on screen, if a document screen is shown.
    fn read_document(&self, app: &AppWindow) -> Option<DocumentForm> {
        let documents = app.global::<Documents>();
        let rows: Vec<DocumentLine> = documents.get_lines().iter().collect();
        let inner = self.lock();
        let data = &inner.documents;
        let kind = data.shown?;
        let payment = if documents.get_cash() {
            PaymentForm::Cash {
                money_account_id: id_at(&data.account_ids, documents.get_account_index(), 0),
                amount: documents.get_amount().into(),
            }
        } else {
            PaymentForm::Credit {
                due_date: documents.get_due_date().into(),
            }
        };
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
            payment,
            lines,
        })
    }

    /// Shows the live totals, or a dash while the lines cannot be added up yet, and whether the
    /// currency is a foreign one (which shows the rate).
    fn refresh_preview(&self, app: &AppWindow) {
        let documents = app.global::<Documents>();
        let base = self.base_currency();
        let currency =
            Currency::parse(documents.get_currency().trim().to_uppercase().as_str()).ok();
        documents.set_foreign(currency.is_some() && currency != base);
        documents.set_cash(documents.get_payment_index() != 1);
        let totals = self
            .read_document(app)
            .and_then(|form| form.totals().ok())
            .zip(currency);
        let (subtotal, tax, total) = match totals {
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
            "rate" => {
                let mut inner = self.lock();
                inner.documents.rate_epoch += 1;
                inner.documents.rate_suggested = false;
            }
            "currency" | "date" => self.ask_for_rate(&app),
            _ => {}
        }
        self.refresh_preview(&app);
    }

    /// Asks for the suggested rate of the document's currency and date when it is a foreign
    /// currency and the user has not typed a rate. A suggestion that comes back after the
    /// currency, the date or the rate changed again is dropped.
    fn ask_for_rate(&self, app: &AppWindow) {
        let documents = app.global::<Documents>();
        let (epoch, kind, had_suggestion) = {
            let mut inner = self.lock();
            let data = &mut inner.documents;
            data.rate_epoch += 1;
            let had = std::mem::take(&mut data.rate_suggested);
            (data.rate_epoch, data.shown, had)
        };
        if had_suggestion {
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
                {
                    let inner = this.lock();
                    if inner.documents.rate_epoch != epoch || inner.documents.shown != Some(kind) {
                        return;
                    }
                }
                this.with_window(|app| {
                    let documents = app.global::<Documents>();
                    if documents.get_rate().trim().is_empty() {
                        documents.set_rate(rate.into());
                        this.lock().documents.rate_suggested = true;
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

    /// The user typed `text` in `field` (`quantity`, `unit_price` or `serials`) of line `row`.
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
            "serials" => {
                line.serials = text.into();
                line.serials_error = "".into();
            }
            _ => return,
        }
        lines.set_row_data(row, line);
        self.refresh_preview(&app);
    }

    /// The user picked entry `index` of the `product` or `tax` drop-down of line `row`.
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
            let get = |field: &str| errors.get(&line_key(row, field)).unwrap_or_default().into();
            line.product_error = get("product_id");
            line.quantity_error = get("quantity");
            line.unit_price_error = get("unit_price");
            line.serials_error = get("serials");
            lines.set_row_data(row, line);
        }
    }

    /// Records the document on the form. `busy` is set before anything is sent and checked
    /// first, so a second click while the first post runs sends nothing. Once recorded, its
    /// warnings are shown, a new document starts and the list is reloaded.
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
        let Some(form) = self.read_document(&app) else {
            return;
        };
        let products: Vec<ProductDto> = self
            .lock()
            .documents
            .products
            .iter()
            .filter_map(copy)
            .collect();
        self.show_document_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let kind = form.kind;
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match post_document(&client, &form, base, &products).await {
                    Ok(posted) => Ok(posted),
                    Err(PostError::Invalid(errors)) => Err(Err(errors)),
                    Err(PostError::Failed(error)) => Err(Ok(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))),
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
                let still_shown = this.lock().documents.shown == Some(kind);
                match result {
                    Ok(posted) => {
                        let notes = {
                            let inner = this.lock();
                            let data = &inner.documents;
                            warning_notes(&posted.warnings, &data.products, &data.accounts)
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
                        if still_shown {
                            this.new_document(&app);
                            this.render_documents(&app);
                            let key = app.get_current_screen();
                            this.open_documents(&key);
                        }
                    }
                    Err(Err(errors)) if still_shown => this.show_document_errors(&app, &errors),
                    Err(Err(_)) => {}
                    Err(Ok(error)) => this.fail(error),
                }
            },
        );
    }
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
