//! Inventory adjustments (shrinkage and physical counts), fixed assets (their purchase and their
//! disposal) and the opening balance: the forms, the checks made before anything is sent (only
//! the rules the API itself applies), the API's answer shown on the right field or line, and the
//! three screens. The opening is a wizard of four steps (money, stock, receivables and payables,
//! fixed assets) and a summary; its draft lives in the window, so it survives moving between
//! steps.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use gridflow_api::ops::Warning;
use gridflow_api::ops::adjustment::{
    AdjustmentDirection, AdjustmentKind, AdjustmentLine, AdjustmentRequest,
};
use gridflow_api::ops::asset::{AssetPurchaseRequest, DisposalProceeds, DisposalRequest};
use gridflow_api::ops::opening::{
    MAX_ENTRIES, OpeningAsset, OpeningMoney, OpeningOpenItem, OpeningRequest, OpeningSerial,
    OpeningStock,
};
use gridflow_api::routes::contacts::ContactDto;
use gridflow_api::routes::fixed_assets::{DisposalResponse, FixedAssetDto};
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::operations::{OperationDetailDto, OperationDto, OperationsQuery};
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{
    AmountError, AssetCategory, Currency, ExchangeRate, Money, Sign, SystemAccount, TaxTreatment,
    convert, format_amount, format_percent_bp, parse_percent_bp,
};
use gridflow_store::{OpenItemKind, OperationKind, ProductKind};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem};
use uuid::Uuid;

use super::catalogs::copy;
use super::documents::{
    CheckedHeader, DraftKey, FormKey, HeaderText, MAX_LINES, PaymentForm, PostError,
    PostedDocument, RECENT_LIMIT, RateGuard, TaxChoice, amount_text, check_header, check_serials,
    clean_serials, date_field, description_field, id_at, index_of, left_behind, line_count,
    line_key, list_key, memo_field, model, not_recorded, on_form_line, operation_rows,
    parse_quantity, payment_of, rate_text, refusal, refusal_in, split_serials, suggest_rate,
    tax_choice, today, warning_notes,
};
use super::operations::{CorrectionDraft, CorrectionForm};
use super::settlements::{account_field, rate_field};
use super::startup::FormErrors;
use super::{Controller, DoubtfulForm, FormName, Screen, UiError, parse_money, resolve_error};
use crate::{
    AdjustmentErrors, AdjustmentLine as AdjustmentRow, Adjustments, AppWindow, AssetErrors,
    DisposalErrors, FixedAssets, Messages, OpeningAssetLine, OpeningErrors, OpeningItemLine,
    OpeningMoneyLine, OpeningStockLine, OpeningWizard, PostedWarning,
};

/// The highest annual depreciation rate the API takes: 100 % a year.
const MAX_ANNUAL_RATE_BP: u32 = 10_000;
/// The `Messages.label-text` keys of the ways to pay, in the order of the payment drop-down.
const PAYMENT_KEYS: [&str; 2] = ["paid_now", "on_credit"];
/// The adjustment kinds, in the order of the screen's drop-down.
const ADJUSTMENT_KINDS: [AdjustmentKind; 2] = [AdjustmentKind::Shrinkage, AdjustmentKind::Count];
/// The directions of a count, in the order of the screen's drop-down.
const DIRECTIONS: [AdjustmentDirection; 2] = [AdjustmentDirection::Out, AdjustmentDirection::In];
/// The open items of the opening, in the order of a line's drop-down.
const ITEM_KINDS: [OpenItemKind; 2] = [OpenItemKind::Receivable, OpenItemKind::Payable];
/// The last step of the opening wizard: the summary.
const SUMMARY_STEP: i32 = 4;

fn at<T: Copy>(items: &[T], index: i32) -> Option<T> {
    usize::try_from(index)
        .ok()
        .and_then(|index| items.get(index).copied())
}

fn position<T: PartialEq>(items: &[T], item: &T) -> i32 {
    items
        .iter()
        .position(|candidate| candidate == item)
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(0)
}

fn adjustment_kind_key(kind: AdjustmentKind) -> &'static str {
    match kind {
        AdjustmentKind::Shrinkage => "shrinkage",
        AdjustmentKind::Count => "count",
    }
}

fn direction_key(direction: AdjustmentDirection) -> &'static str {
    match direction {
        AdjustmentDirection::Out => "shortage",
        AdjustmentDirection::In => "surplus",
    }
}

fn item_kind_key(kind: OpenItemKind) -> &'static str {
    match kind {
        OpenItemKind::Receivable => "receivable",
        OpenItemKind::Payable => "payable",
    }
}

/// An amount typed in `text`, in `currency`, or its error under `field`.
fn money_field(
    errors: &mut FormErrors,
    field: impl Into<String>,
    text: &str,
    currency: Currency,
    sign: Sign,
) -> Option<i64> {
    parse_money(text, currency, sign)
        .map_err(|code| errors.add(field, code))
        .ok()
}

/// An annual depreciation rate typed as a percent (`30`, `12.5 %`), in basis points from 1 to
/// 10000, or its error under `field`.
fn percent_field(errors: &mut FormErrors, field: impl Into<String>, text: &str) -> Option<u32> {
    match parse_percent_bp(text) {
        Ok(bp) if (1..=MAX_ANNUAL_RATE_BP).contains(&bp) => Some(bp),
        Ok(_) | Err(AmountError::Negative | AmountError::TooLarge) => {
            errors.add(field, "rate_range");
            None
        }
        Err(AmountError::Empty) => {
            errors.add(field, "required");
            None
        }
        Err(_) => {
            errors.add(field, "invalid_percent");
            None
        }
    }
}

/// The product `id` names under `field`: required, one of `products`, and not a service (only
/// goods have stock).
fn stock_product<'a>(
    errors: &mut FormErrors,
    field: String,
    id: Option<Uuid>,
    products: &'a [ProductDto],
) -> Option<&'a ProductDto> {
    let Some(id) = id else {
        errors.add(field, "required");
        return None;
    };
    match products.iter().find(|product| product.id == id) {
        None => {
            errors.add(field, "unknown_product");
            None
        }
        Some(product) if product.kind == ProductKind::Service => {
            errors.add(field, "service_no_stock");
            None
        }
        Some(product) => Some(product),
    }
}

/// The serial number rules of line `index` of `list` ([`check_serials`]), keyed
/// `<list>[i].<field>`.
fn list_serials(
    errors: &mut FormErrors,
    list: &str,
    index: usize,
    product: &ProductDto,
    quantity: &str,
    serials: &[String],
    seen: &mut HashSet<(Uuid, String)>,
) {
    let mut found = FormErrors::default();
    check_serials(
        &mut found,
        index,
        product.id,
        product.serial_tracked,
        quantity,
        serials,
        seen,
    );
    for (key, code) in found.0 {
        errors.add(key.replacen("lines[", &format!("{list}["), 1), &code);
    }
}

/// The rate an asset of `category` is suggested to depreciate at, as a percent: the API's own
/// default ([`AssetCategory::default_rate_bp`], LISR art. 34).
pub fn suggested_rate(category: AssetCategory) -> String {
    format_percent_bp(category.default_rate_bp())
}

/// A line of an inventory adjustment, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdjustmentLineForm {
    pub product_id: Option<Uuid>,
    pub quantity: String,
    /// What the units that come in are worth in all, in the base currency; only read when stock
    /// comes in.
    pub value: String,
    /// One per unit of a serial-tracked product.
    pub serials: Vec<String>,
}

/// Shrinkage ("merma", §7.6) or a physical count (§7.7), as typed. Every line goes the same
/// way: shrinkage only takes stock out; a count takes it out (a shortage) or brings it in (a
/// surplus, at the value typed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentForm {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub kind: AdjustmentKind,
    /// Only read for a count.
    pub direction: AdjustmentDirection,
    pub memo: String,
    pub lines: Vec<AdjustmentLineForm>,
}

impl AdjustmentForm {
    /// The way the stock moves: out for shrinkage, the chosen way for a count.
    pub fn direction(&self) -> AdjustmentDirection {
        match self.kind {
            AdjustmentKind::Shrinkage => AdjustmentDirection::Out,
            AdjustmentKind::Count => self.direction,
        }
    }

    /// The request, or the fields to fix (lines keyed `lines[i].<field>`): each line names a
    /// product with stock (`products`), a positive quantity and the serial numbers of a tracked
    /// one; stock that comes in takes its value in the base currency `base`.
    pub fn to_request(
        &self,
        base: Currency,
        products: &[ProductDto],
    ) -> Result<AdjustmentRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let memo = memo_field(&mut errors, &self.memo);
        line_count(&mut errors, self.lines.len());
        let direction = self.direction();
        let mut seen = HashSet::new();
        let mut lines = Vec::with_capacity(self.lines.len());
        for (index, line) in self.lines.iter().enumerate() {
            let product = stock_product(
                &mut errors,
                line_key(index, "product_id"),
                line.product_id,
                products,
            );
            let quantity = parse_quantity(&line.quantity)
                .map_err(|code| errors.add(line_key(index, "quantity"), code))
                .ok();
            let value = (direction == AdjustmentDirection::In)
                .then(|| {
                    money_field(
                        &mut errors,
                        line_key(index, "value"),
                        &line.value,
                        base,
                        Sign::NonNegative,
                    )
                })
                .flatten();
            if let Some(product) = product {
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
            if let (Some(product), Some(quantity)) = (product, quantity) {
                let serials = clean_serials(&line.serials);
                lines.push(AdjustmentLine {
                    product_id: product.id,
                    kind: self.kind,
                    direction,
                    quantity,
                    value_base: value,
                    serials: (!serials.is_empty()).then_some(serials),
                });
            }
        }
        match date {
            Some(date) if errors.is_empty() => Ok(AdjustmentRequest { date, memo, lines }),
            _ => Err(errors),
        }
    }
}

/// An adjustment the API recorded.
#[derive(Debug)]
pub struct PostedAdjustment {
    pub operation_id: Uuid,
    /// What the stock that left cost, FIFO or by serial number, in minor units of the base
    /// currency (the API's own figure).
    pub cost_base: i64,
    /// What the stock that came in is worth, in minor units of the base currency.
    pub value_base: i64,
    pub warnings: Vec<Warning>,
}

impl From<PostedOperationResponse> for PostedAdjustment {
    fn from(response: PostedOperationResponse) -> PostedAdjustment {
        let lines = &response.operation.lines;
        PostedAdjustment {
            operation_id: response.operation.header.id,
            cost_base: lines.iter().map(|line| line.cost_base).sum(),
            value_base: lines.iter().map(|line| line.subtotal_base).sum(),
            warnings: response.warnings,
        }
    }
}

/// Checks and records the adjustment `form`; `products` are the catalog (for the stock and
/// serial number rules).
pub async fn post_adjustment(
    client: &ApiClient,
    key: DraftKey,
    form: &AdjustmentForm,
    base: Currency,
    products: &[ProductDto],
) -> Result<PostedAdjustment, PostError> {
    let request = form
        .to_request(base, products)
        .map_err(PostError::Invalid)?;
    client
        .inventory_adjustment(key.uuid(), &request)
        .await
        .map(PostedAdjustment::from)
        .map_err(refusal)
}

/// The purchase of a fixed asset, as typed: the header of a purchase and one asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetForm {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The supplier.
    pub contact_id: Option<Uuid>,
    pub currency: String,
    /// Only read for a foreign currency.
    pub rate: String,
    pub memo: String,
    pub payment: PaymentForm,
    pub name: String,
    pub category: AssetCategory,
    /// The cost before tax, in the document currency.
    pub subtotal: String,
    pub tax: TaxChoice,
    /// A percent; [`suggested_rate`] of the category until the user writes another one.
    pub annual_rate: String,
    /// `YYYY-MM-DD`, on or after the date.
    pub in_service_date: String,
}

impl AssetForm {
    /// The asset purchase `detail` recorded (`None` for any other operation, or for another
    /// asset than `asset`, the one it bought), as a form dated `date`: the purchase header
    /// ([`payment_of`] with `due_date`, the due date of its payable), and the asset's name,
    /// category, cost, VAT, annual rate and in-service date, which moves to `date` when it was
    /// earlier (the API refuses an asset in service before its purchase).
    pub fn from_operation(
        detail: &OperationDetailDto,
        asset: &FixedAssetDto,
        due_date: Option<NaiveDate>,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<AssetForm> {
        if detail.header.kind != OperationKind::AssetPurchase {
            return None;
        }
        let line = detail
            .lines
            .iter()
            .find(|line| line.fixed_asset_id == Some(asset.id))?;
        let currency = Currency::parse(&detail.header.currency).ok()?;
        let mut form = AssetForm {
            date: date.to_owned(),
            contact_id: detail.header.contact_id,
            currency: currency.code().to_owned(),
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
            payment: payment_of(detail, due_date, accounts),
            name: asset.name.clone(),
            category: asset.category,
            subtotal: amount_text(line.subtotal, currency),
            tax: tax_choice(line.treatment),
            annual_rate: format_percent_bp(asset.annual_rate_bp),
            in_service_date: asset.in_service_date.to_string(),
        };
        form.set_date(date);
        Some(form)
    }

    /// Dates the purchase `date`; the in-service date follows when it was earlier.
    pub fn set_date(&mut self, date: &str) {
        self.date = date.to_owned();
        if let (Ok(date), Ok(in_service)) = (
            NaiveDate::parse_from_str(date, "%Y-%m-%d"),
            NaiveDate::parse_from_str(&self.in_service_date, "%Y-%m-%d"),
        ) && in_service < date
        {
            self.in_service_date = date.to_string();
        }
    }

    /// The request, or the fields to fix, with the API's rules: the purchase header of a
    /// document (date, currency and rate, cash or credit), a name, a positive cost, a rate from
    /// 0.01 % to 100 % and an in-service date not before the date.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<AssetPurchaseRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let header = HeaderText {
            date: &self.date,
            currency: &self.currency,
            rate: &self.rate,
            memo: &self.memo,
            payment: &self.payment,
        };
        let (currency, header) = check_header(&mut errors, &header, base, accounts);
        let name = description_field(&mut errors, "name".to_owned(), &self.name);
        let subtotal = currency.and_then(|currency| {
            money_field(
                &mut errors,
                "subtotal",
                &self.subtotal,
                currency,
                Sign::Positive,
            )
        });
        let annual_rate_bp = percent_field(&mut errors, "annual_rate", &self.annual_rate);
        let in_service = date_field(&mut errors, "in_service_date", &self.in_service_date, true);
        if let (Some(in_service), Some(header)) = (in_service, &header)
            && in_service < header.date
        {
            errors.add("in_service_date", "in_service_before_date");
        }
        match (header, name, subtotal, annual_rate_bp, in_service) {
            (
                Some(CheckedHeader {
                    date,
                    currency,
                    rate,
                    memo,
                    payment,
                }),
                Some(name),
                Some(subtotal),
                Some(annual_rate_bp),
                Some(in_service_date),
            ) if errors.is_empty() => Ok(AssetPurchaseRequest {
                date,
                contact_id: self.contact_id,
                currency: currency.code().to_owned(),
                rate,
                memo,
                payment,
                name,
                category: self.category,
                subtotal,
                tax: self.tax.treatment(),
                annual_rate_bp: Some(annual_rate_bp),
                in_service_date,
            }),
            _ => Err(errors),
        }
    }
}

/// Checks and records the asset purchase `form`.
pub async fn post_asset(
    client: &ApiClient,
    key: DraftKey,
    form: &AssetForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts)
        .map_err(PostError::Invalid)?;
    client
        .fixed_asset(key.uuid(), &request)
        .await
        .map(PostedDocument::from)
        .map_err(refusal)
}

/// The disposal of a fixed asset, as typed: sold (with a price into a money account) or written
/// off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisposalForm {
    pub asset_id: Option<Uuid>,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub memo: String,
    /// Sold; otherwise written off and the price is not read.
    pub sold: bool,
    /// An account in the base currency.
    pub money_account_id: Option<Uuid>,
    /// The price before tax, in the base currency; zero or more.
    pub price: String,
    pub tax: TaxChoice,
}

impl DisposalForm {
    /// The asset disposal `detail` recorded (`None` for any other operation), as a form dated
    /// `date` (§7.7 "Corregir"): the asset it took out of use, sold into the account its money
    /// went to at its price and VAT, or written off when no money moved and nothing was charged
    /// (a sale at a price of zero with no VAT books the same entry).
    pub fn from_operation(detail: &OperationDetailDto, date: &str) -> Option<DisposalForm> {
        if detail.header.kind != OperationKind::AssetDisposal {
            return None;
        }
        let line = detail
            .lines
            .iter()
            .find(|line| line.fixed_asset_id.is_some())?;
        let currency = Currency::parse(&detail.header.currency).ok()?;
        let movement = detail.movements.first();
        let sold =
            movement.is_some() || line.subtotal != 0 || line.treatment != TaxTreatment::Exempt;
        Some(DisposalForm {
            asset_id: line.fixed_asset_id,
            date: date.to_owned(),
            memo: detail.header.memo.clone(),
            sold,
            money_account_id: movement.map(|movement| movement.money_account_id),
            price: if sold {
                amount_text(line.subtotal, currency)
            } else {
                String::new()
            },
            tax: if sold {
                tax_choice(line.treatment)
            } else {
                TaxChoice::Exempt
            },
        })
    }

    /// The asset and the request, or the fields to fix: a sale goes into a money account in the
    /// base currency `base` (as the API requires) at a price of zero or more.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<(Uuid, DisposalRequest), FormErrors> {
        let mut errors = FormErrors::default();
        if self.asset_id.is_none() {
            errors.add("asset_id", "required");
        }
        let date = date_field(&mut errors, "date", &self.date, true);
        let memo = memo_field(&mut errors, &self.memo);
        let proceeds = if self.sold {
            let account = account_field(
                &mut errors,
                "money_account_id",
                self.money_account_id,
                accounts,
            );
            if account.is_some_and(|account| account.currency != base) {
                errors.add("money_account_id", "base_account");
            }
            let price = money_field(&mut errors, "price", &self.price, base, Sign::NonNegative);
            match (account, price) {
                (Some(account), Some(subtotal)) => Some(DisposalProceeds {
                    money_account_id: account.id,
                    subtotal,
                    tax: self.tax.treatment(),
                }),
                _ => None,
            }
        } else {
            None
        };
        match (self.asset_id, date) {
            (Some(asset_id), Some(date)) if errors.is_empty() => Ok((
                asset_id,
                DisposalRequest {
                    date,
                    memo,
                    proceeds,
                },
            )),
            _ => Err(errors),
        }
    }
}

/// The gain (positive) or loss (negative) a disposal booked, read from the entry the API
/// posted: what it credited to Other income less what it debited to Other expenses.
pub fn gain_or_loss(operation: &OperationDetailDto) -> i64 {
    let income = SystemAccount::OtherIncome.key();
    let expenses = SystemAccount::OtherExpenses.key();
    operation
        .entry
        .lines
        .iter()
        .filter(|line| line.account == income || line.account == expenses)
        .map(|line| line.credit - line.debit)
        .sum()
}

/// A disposal the API recorded.
#[derive(Debug)]
pub struct PostedDisposal {
    pub operation_id: Uuid,
    /// The gain (positive) or loss (negative) the API booked, in minor units of the base
    /// currency ([`gain_or_loss`]).
    pub gain_or_loss: i64,
    /// The months of depreciation the API posted before the disposal.
    pub depreciation_months: usize,
    pub warnings: Vec<Warning>,
}

impl From<DisposalResponse> for PostedDisposal {
    fn from(response: DisposalResponse) -> PostedDisposal {
        PostedDisposal {
            operation_id: response.operation.header.id,
            gain_or_loss: gain_or_loss(&response.operation),
            depreciation_months: response.depreciation_operation_ids.len(),
            warnings: response.warnings,
        }
    }
}

/// Checks and records the disposal `form`.
pub async fn post_disposal(
    client: &ApiClient,
    key: DraftKey,
    form: &DisposalForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Result<PostedDisposal, PostError> {
    let (asset_id, request) = form
        .to_request(base, accounts)
        .map_err(PostError::Invalid)?;
    client
        .dispose_fixed_asset(asset_id, key.uuid(), &request)
        .await
        .map(PostedDisposal::from)
        .map_err(refusal)
}

/// A money account balance of the opening, as typed; a line left blank is skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpeningMoneyForm {
    pub money_account_id: Option<Uuid>,
    /// In the account's currency.
    pub amount: String,
    /// Only read for an account in a foreign currency.
    pub rate: String,
}

impl OpeningMoneyForm {
    fn is_blank(&self) -> bool {
        self.money_account_id.is_none()
            && self.amount.trim().is_empty()
            && self.rate.trim().is_empty()
    }
}

/// Goods in stock at the opening, as typed; a line left blank is skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpeningStockForm {
    pub product_id: Option<Uuid>,
    pub quantity: String,
    /// What the goods of the line cost in all, in the base currency. The units of a
    /// serial-tracked product share it evenly (the first units take the cents left over).
    pub cost: String,
    /// One per unit of a serial-tracked product.
    pub serials: Vec<String>,
}

impl OpeningStockForm {
    fn is_blank(&self) -> bool {
        self.product_id.is_none()
            && self.quantity.trim().is_empty()
            && self.cost.trim().is_empty()
            && clean_serials(&self.serials).is_empty()
    }
}

/// A receivable or payable still open at the opening, as typed; a line with no contact and no
/// amounts is skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningItemForm {
    pub kind: OpenItemKind,
    pub contact_id: Option<Uuid>,
    pub currency: String,
    pub amount: String,
    /// Only read for a foreign currency.
    pub rate: String,
    /// The VAT in the amount still pending, in the base currency; blank is zero.
    pub vat_pending: String,
    /// `YYYY-MM-DD`; blank is none.
    pub due_date: String,
}

impl OpeningItemForm {
    fn is_blank(&self) -> bool {
        self.contact_id.is_none()
            && [&self.amount, &self.rate, &self.vat_pending, &self.due_date]
                .iter()
                .all(|text| text.trim().is_empty())
    }
}

/// A fixed asset already in use at the opening, as typed; a line with no name and no amounts is
/// skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningAssetForm {
    pub name: String,
    pub category: AssetCategory,
    /// The cost before tax, in the base currency.
    pub cost: String,
    /// A percent; [`suggested_rate`] of the category until the user writes another one.
    pub annual_rate: String,
    /// `YYYY-MM-DD`, on or before the opening date.
    pub in_service_date: String,
    /// The depreciation accumulated through the opening date's month, in the base currency;
    /// blank is zero.
    pub accumulated: String,
}

impl OpeningAssetForm {
    /// A blank line of `category`, with its suggested rate.
    pub fn blank(category: AssetCategory) -> OpeningAssetForm {
        OpeningAssetForm {
            name: String::new(),
            category,
            cost: String::new(),
            annual_rate: suggested_rate(category),
            in_service_date: String::new(),
            accumulated: String::new(),
        }
    }

    fn is_blank(&self) -> bool {
        [
            &self.name,
            &self.cost,
            &self.in_service_date,
            &self.accumulated,
        ]
        .iter()
        .all(|text| text.trim().is_empty())
    }
}

/// The opening balance (§7.7), as typed in the four steps of the wizard. Errors of a line are
/// keyed `money[i].<field>`, `stock[i].<field>`, `open_items[i].<field>` and
/// `assets[i].<field>`, by the line's place on screen, blank lines included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningForm {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub memo: String,
    pub money: Vec<OpeningMoneyForm>,
    pub stock: Vec<OpeningStockForm>,
    pub open_items: Vec<OpeningItemForm>,
    pub assets: Vec<OpeningAssetForm>,
}

/// How many balances of each part an opening records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpeningSummary {
    pub money: usize,
    pub stock: usize,
    pub receivables: usize,
    pub payables: usize,
    pub assets: usize,
}

/// The date an opening defaults to: the day before the first period of use (§7.7). While no
/// period is closed, that period is the current month (of `today`), so the opening falls on the
/// last day of the month before; once a period is closed it cannot be told from the settings
/// (and an opening must come after it), so there is no default and the date is asked for.
pub fn default_opening_date(
    closed_through: Option<NaiveDate>,
    today: NaiveDate,
) -> Option<NaiveDate> {
    if closed_through.is_some() {
        return None;
    }
    today.with_day(1)?.pred_opt()
}

/// `cost` shared by `units` serial numbers: equal parts, the first ones taking a minor unit more
/// until the sum is exactly `cost`.
fn split_cost(cost: i64, units: usize) -> Vec<i64> {
    let Ok(count) = i64::try_from(units) else {
        return Vec::new();
    };
    if count == 0 {
        return Vec::new();
    }
    let share = cost / count;
    let left = cost % count;
    (0..count)
        .map(|unit| if unit < left { share + 1 } else { share })
        .collect()
}

/// A date typed as `YYYY-MM-DD` under `field`, like [`date_field`] for a line's field.
fn date_at(
    errors: &mut FormErrors,
    field: String,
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
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| errors.add(field, "invalid_date"))
        .ok()
}

/// A currency typed in `text`, any case, or its error under `field`.
fn currency_of(errors: &mut FormErrors, field: String, text: &str) -> Option<Currency> {
    let code = text.trim().to_uppercase();
    if code.is_empty() {
        errors.add(field, "required");
        return None;
    }
    Currency::parse(&code)
        .map_err(|_| errors.add(field, "invalid_currency"))
        .ok()
}

impl OpeningForm {
    /// What the opening records, blank lines left out.
    pub fn summary(&self) -> OpeningSummary {
        let items = |kind: OpenItemKind| {
            self.open_items
                .iter()
                .filter(|item| !item.is_blank() && item.kind == kind)
                .count()
        };
        OpeningSummary {
            money: self.money.iter().filter(|line| !line.is_blank()).count(),
            stock: self.stock.iter().filter(|line| !line.is_blank()).count(),
            receivables: items(OpenItemKind::Receivable),
            payables: items(OpenItemKind::Payable),
            assets: self.assets.iter().filter(|line| !line.is_blank()).count(),
        }
    }

    fn money_lines(
        &self,
        errors: &mut FormErrors,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Vec<OpeningMoney> {
        let mut money = Vec::new();
        for (index, line) in self.money.iter().enumerate() {
            if line.is_blank() {
                continue;
            }
            let key = |field: &str| list_key("money", index, field);
            let account = account_field(
                errors,
                &key("money_account_id"),
                line.money_account_id,
                accounts,
            );
            let Some(account) = account else {
                continue;
            };
            let amount = money_field(
                errors,
                key("amount"),
                &line.amount,
                account.currency,
                Sign::Positive,
            );
            let rate = (account.currency != base)
                .then(|| rate_field(errors, &key("rate"), &line.rate))
                .flatten();
            if let Some(amount) = amount {
                money.push(OpeningMoney {
                    money_account_id: account.id,
                    amount,
                    rate,
                });
            }
        }
        money
    }

    fn stock_lines(
        &self,
        errors: &mut FormErrors,
        base: Currency,
        products: &[ProductDto],
    ) -> Vec<OpeningStock> {
        let mut seen = HashSet::new();
        let mut stock = Vec::new();
        for (index, line) in self.stock.iter().enumerate() {
            if line.is_blank() {
                continue;
            }
            let key = |field: &str| list_key("stock", index, field);
            let product = stock_product(errors, key("product_id"), line.product_id, products);
            let quantity = parse_quantity(&line.quantity)
                .map_err(|code| errors.add(key("quantity"), code))
                .ok();
            let cost = money_field(errors, key("cost"), &line.cost, base, Sign::NonNegative);
            let Some(product) = product else {
                continue;
            };
            list_serials(
                errors,
                "stock",
                index,
                product,
                &line.quantity,
                &line.serials,
                &mut seen,
            );
            if let (Some(quantity), Some(cost_base)) = (quantity, cost) {
                let serials = clean_serials(&line.serials);
                let costs = split_cost(cost_base, serials.len());
                stock.push(OpeningStock {
                    product_id: product.id,
                    quantity,
                    cost_base,
                    serials: (!serials.is_empty()).then(|| {
                        serials
                            .into_iter()
                            .zip(costs)
                            .map(|(serial, cost_base)| OpeningSerial { serial, cost_base })
                            .collect()
                    }),
                });
            }
        }
        stock
    }

    fn item_lines(
        &self,
        errors: &mut FormErrors,
        base: Currency,
    ) -> (Vec<OpeningOpenItem>, Vec<OpeningOpenItem>) {
        let mut receivables = Vec::new();
        let mut payables = Vec::new();
        for (index, line) in self.open_items.iter().enumerate() {
            if line.is_blank() {
                continue;
            }
            let key = |field: &str| list_key("open_items", index, field);
            if line.contact_id.is_none() {
                errors.add(key("contact_id"), "required");
            }
            let currency = currency_of(errors, key("currency"), &line.currency);
            let amount = currency.and_then(|currency| {
                money_field(
                    errors,
                    key("amount"),
                    &line.amount,
                    currency,
                    Sign::Positive,
                )
            });
            let rate = currency
                .filter(|currency| *currency != base)
                .and_then(|_| rate_field(errors, &key("rate"), &line.rate));
            let vat = if line.vat_pending.trim().is_empty() {
                Some(0)
            } else {
                money_field(
                    errors,
                    key("vat_pending"),
                    &line.vat_pending,
                    base,
                    Sign::NonNegative,
                )
            };
            let value_base = match (currency, amount, &rate) {
                (Some(currency), Some(amount), None) if currency == base => Some(amount),
                (Some(currency), Some(amount), Some(rate)) => ExchangeRate::parse(rate)
                    .ok()
                    .and_then(|rate| convert(Money::new(amount, currency), rate, base).ok())
                    .map(|value| value.minor),
                _ => None,
            };
            if let (Some(value_base), Some(vat)) = (value_base, vat)
                && vat > value_base
            {
                errors.add(key("vat_pending"), "vat_above_amount");
            }
            let due_date = date_at(errors, key("due_date"), &line.due_date, false);
            if let (Some(contact_id), Some(currency), Some(amount), Some(vat_pending_base)) =
                (line.contact_id, currency, amount, vat)
            {
                let item = OpeningOpenItem {
                    contact_id,
                    currency: currency.code().to_owned(),
                    amount,
                    rate,
                    vat_pending_base,
                    due_date,
                };
                match line.kind {
                    OpenItemKind::Receivable => receivables.push(item),
                    OpenItemKind::Payable => payables.push(item),
                }
            }
        }
        (receivables, payables)
    }

    fn asset_lines(
        &self,
        errors: &mut FormErrors,
        base: Currency,
        date: Option<NaiveDate>,
    ) -> Vec<OpeningAsset> {
        let mut assets = Vec::new();
        for (index, line) in self.assets.iter().enumerate() {
            if line.is_blank() {
                continue;
            }
            let key = |field: &str| list_key("assets", index, field);
            let name = description_field(errors, key("name"), &line.name);
            let cost = money_field(errors, key("cost"), &line.cost, base, Sign::Positive);
            let annual_rate_bp = percent_field(errors, key("annual_rate"), &line.annual_rate);
            let in_service = date_at(errors, key("in_service_date"), &line.in_service_date, true);
            if let (Some(in_service), Some(date)) = (in_service, date)
                && in_service > date
            {
                errors.add(key("in_service_date"), "in_service_after_date");
            }
            let accumulated = if line.accumulated.trim().is_empty() {
                Some(0)
            } else {
                money_field(
                    errors,
                    key("accumulated"),
                    &line.accumulated,
                    base,
                    Sign::NonNegative,
                )
            };
            if let (Some(cost), Some(accumulated)) = (cost, accumulated)
                && accumulated > cost
            {
                errors.add(key("accumulated"), "exceeds_cost");
            }
            if let (
                Some(name),
                Some(cost_base),
                Some(rate),
                Some(in_service_date),
                Some(accumulated_base),
            ) = (name, cost, annual_rate_bp, in_service, accumulated)
            {
                assets.push(OpeningAsset {
                    name,
                    category: line.category,
                    cost_base,
                    annual_rate_bp: Some(rate),
                    in_service_date,
                    accumulated_base,
                });
            }
        }
        assets
    }

    /// The request, or the fields to fix, with the API's rules: at least one balance; money in
    /// each account's currency (a rate for a foreign one); stock of goods with a cost of zero or
    /// more and the serial numbers of tracked products; receivables and payables of an active
    /// contact (a rate for a foreign currency); assets with a positive cost, a rate from 0.01 %
    /// to 100 %, in service on or before the date and no more depreciated than they cost.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
        products: &[ProductDto],
    ) -> Result<OpeningRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let memo = memo_field(&mut errors, &self.memo);
        let money = self.money_lines(&mut errors, base, accounts);
        let inventory = self.stock_lines(&mut errors, base, products);
        let (receivables, payables) = self.item_lines(&mut errors, base);
        let assets = self.asset_lines(&mut errors, base, date);
        let summary = self.summary();
        if summary == OpeningSummary::default() {
            errors.add("opening", "no_balances");
        }
        for (list, count) in [
            ("money", summary.money),
            ("stock", summary.stock),
            ("open_items", summary.receivables.max(summary.payables)),
            ("assets", summary.assets),
        ] {
            if count > MAX_ENTRIES {
                errors.add(list, "too_many_entries");
            }
        }
        match date {
            Some(date) if errors.is_empty() => Ok(OpeningRequest {
                date,
                memo,
                money,
                inventory,
                receivables,
                payables,
                assets,
            }),
            _ => Err(errors),
        }
    }
}

/// Checks and records the opening `form`. `409 opening_exists` comes back as the form's error,
/// with the help topic that explains when an opening can be redone.
pub async fn post_opening(
    client: &ApiClient,
    key: DraftKey,
    form: &OpeningForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
    products: &[ProductDto],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts, products)
        .map_err(PostError::Invalid)?;
    client
        .opening(key.uuid(), &request)
        .await
        .map(PostedDocument::from)
        .map_err(|error| {
            let sent = (0..form.stock.len()).filter(|&index| !form.stock[index].is_blank());
            refusal_in("stock", on_form_line(error, sent))
        })
}

/// The latest operations of `kind`, newest first.
pub(super) async fn recent_operations(
    client: &ApiClient,
    kind: OperationKind,
) -> Result<Vec<OperationDto>, ClientError> {
    let query = OperationsQuery {
        kind: Some(kind),
        from: None,
        to: None,
        status: None,
        contact_id: None,
        limit: Some(RECENT_LIMIT),
        cursor: None,
    };
    Ok(client.operations(&query).await?.operations)
}

/// The products a stock line can take: active goods (not services).
fn stock_products(products: &[ProductDto]) -> Vec<&ProductDto> {
    products
        .iter()
        .filter(|product| product.active && product.kind != ProductKind::Service)
        .collect()
}

/// What the inventory adjustment screen loaded.
#[derive(Debug, Default)]
pub(super) struct AdjustmentData {
    /// The screen was opened since the last sign-in; the lists are empty until its first load.
    shown: bool,
    products: Vec<ProductDto>,
    recent: Vec<OperationDto>,
    /// The ids behind the product drop-down after its first entry ("Choose a product").
    product_ids: Vec<Uuid>,
    /// The key of the adjustment on the form.
    key: FormKey,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
}

impl AdjustmentData {
    /// Whether nobody knows if the adjustment was recorded.
    pub(super) fn in_doubt(&self) -> bool {
        self.key.unanswered()
    }
}

/// What the fixed assets screen loaded.
#[derive(Debug, Default)]
pub(super) struct AssetData {
    shown: bool,
    assets: Vec<FixedAssetDto>,
    contacts: Vec<ContactDto>,
    accounts: Vec<MoneyAccountDto>,
    /// The ids behind the supplier drop-down after its first entry ("No contact").
    contact_ids: Vec<Uuid>,
    /// The ids behind the money account drop-down, in order.
    account_ids: Vec<Uuid>,
    /// The ids behind the proceeds drop-down: the active accounts in the base currency.
    proceeds_ids: Vec<Uuid>,
    /// The ids behind the asset drop-down of a disposal after its first entry ("Choose an
    /// asset"): the active assets.
    asset_ids: Vec<Uuid>,
    /// The VAT choices, in order.
    taxes: Vec<TaxChoice>,
    /// The keys of the purchase and of the disposal being typed.
    pub(super) purchase_key: FormKey,
    disposal_key: FormKey,
    /// Which exchange rate suggestion may still fill the purchase's rate.
    rate: RateGuard,
    generation: u64,
}

impl AssetData {
    /// The forms that nobody knows whether they were recorded; `disposing` is the one on view.
    pub(super) fn doubtful_forms(&self, disposing: bool) -> Vec<DoubtfulForm> {
        [
            (&self.purchase_key, OperationKind::AssetPurchase, !disposing),
            (&self.disposal_key, OperationKind::AssetDisposal, disposing),
        ]
        .into_iter()
        .filter(|(key, ..)| key.unanswered())
        .map(|(_, kind, on_view)| DoubtfulForm {
            screen: Screen::FixedAssets,
            kind: Some(kind),
            on_view,
        })
        .collect()
    }
}

/// What the opening wizard loaded.
#[derive(Debug, Default)]
pub(super) struct OpeningData {
    shown: bool,
    accounts: Vec<MoneyAccountDto>,
    products: Vec<ProductDto>,
    contacts: Vec<ContactDto>,
    /// The ids behind the account, product and contact drop-downs after their first entry.
    account_ids: Vec<Uuid>,
    product_ids: Vec<Uuid>,
    contact_ids: Vec<Uuid>,
    /// The key of the opening on the wizard.
    key: FormKey,
    /// Counts the opening dates: a rate suggested for an older date is dropped.
    rate_epoch: u64,
    generation: u64,
}

impl OpeningData {
    /// Whether nobody knows if the opening was recorded.
    pub(super) fn in_doubt(&self) -> bool {
        self.key.unanswered()
    }
}

/// The currencies of the open items' drop-down: the base currency first, then the others.
fn item_currencies(base: Option<Currency>) -> Vec<Currency> {
    base.into_iter()
        .chain(
            Currency::ALL
                .iter()
                .copied()
                .filter(|currency| Some(*currency) != base),
        )
        .collect()
}

fn adjustment_errors(errors: &FormErrors) -> AdjustmentErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    AdjustmentErrors {
        date: get("date"),
        memo: get("memo"),
        lines: get("lines"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn asset_errors(errors: &FormErrors) -> AssetErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    AssetErrors {
        date: get("date"),
        contact: get("contact_id"),
        currency: get("currency"),
        rate: get("rate"),
        memo: get("memo"),
        money_account: get("payment.money_account_id"),
        amount: get("payment.amount"),
        due_date: get("payment.due_date"),
        name: get("name"),
        subtotal: get("subtotal"),
        annual_rate: get("annual_rate"),
        in_service_date: get("in_service_date"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn disposal_errors(errors: &FormErrors) -> DisposalErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    DisposalErrors {
        asset: get("asset_id"),
        date: get("date"),
        money_account: get("money_account_id"),
        price: get("price"),
        memo: get("memo"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn opening_errors(errors: &FormErrors) -> OpeningErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    OpeningErrors {
        date: get("date"),
        memo: get("memo"),
        opening: get("opening"),
        form: get("form"),
        form_detail: get("form_detail"),
        form_help: get("form_help"),
    }
}

fn warning_rows(warnings: &[Warning], accounts: &[MoneyAccountDto]) -> ModelRc<PostedWarning> {
    model(
        warning_notes(warnings, &[], accounts)
            .into_iter()
            .map(|note| PostedWarning {
                code: note.code.into(),
                detail: note.detail.into(),
                topic: note.help_topic.into(),
            })
            .collect(),
    )
}

fn table_rows(rows: Vec<Vec<SharedString>>) -> ModelRc<ModelRc<StandardListViewItem>> {
    model(
        rows.into_iter()
            .map(|row| model(row.into_iter().map(StandardListViewItem::from).collect()))
            .collect(),
    )
}

fn row_at<T: Clone + 'static>(items: &ModelRc<T>, row: i32) -> Option<(usize, T)> {
    let index = usize::try_from(row).ok()?;
    Some((index, items.row_data(index)?))
}

fn blank_adjustment_line() -> AdjustmentRow {
    AdjustmentRow::default()
}

impl Controller {
    pub(super) fn wire_adjustments(&self, app: &AppWindow) {
        let adjustments = app.global::<Adjustments>();
        let this = self.clone();
        adjustments.on_edited(move |field| this.adjustment_edited(&field));
        let this = self.clone();
        adjustments.on_add_line(move || this.add_adjustment_line());
        let this = self.clone();
        adjustments.on_remove_line(move |row| this.remove_adjustment_line(row));
        let this = self.clone();
        adjustments.on_edit_line(move |row, field, text| {
            this.edit_adjustment_line(row, &field, &text);
        });
        let this = self.clone();
        adjustments.on_choose_product(move |row, index| this.choose_adjustment_product(row, index));
        let this = self.clone();
        adjustments.on_post(move || this.post_adjustment());
        let this = self.clone();
        adjustments.on_clear(move || {
            this.with_window(|app| {
                this.new_adjustment(app);
                this.render_adjustments(app);
            });
        });
    }

    /// The shell opened the screen `key`: the adjustment screen loads the products and its
    /// latest adjustments. Coming back keeps what was being typed.
    pub(super) fn open_adjustments(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Adjustments) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().adjustments.shown, true);
        if first {
            self.with_window(|app| {
                self.new_adjustment(app);
                self.render_adjustments(app);
            });
        }
        self.load_adjustments();
    }

    fn load_adjustments(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.adjustments.generation += 1;
            inner.adjustments.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                tokio::try_join!(
                    client.products(),
                    recent_operations(&client, OperationKind::InventoryAdjustment),
                )
                .map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().adjustments.generation != generation {
                    return;
                }
                match result {
                    Ok((products, recent)) => {
                        {
                            let mut inner = this.lock();
                            inner.adjustments.products = products.products;
                            inner.adjustments.recent = recent;
                        }
                        this.with_window(|app| this.render_adjustments(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Another screen opened: loads still running are dropped.
    pub(super) fn leave_adjustments(&self) {
        self.lock().adjustments.generation += 1;
    }

    /// The session ended by itself: what is typed stays, and no answer will come for it.
    pub(super) fn suspend_adjustments(&self, app: &AppWindow) {
        self.leave_adjustments();
        let errors = self.lock().adjustments.key.interrupted();
        if let Some(errors) = errors {
            self.show_adjustment_errors(app, &errors);
        }
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_adjustments(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let generation = inner.adjustments.generation + 1;
            inner.adjustments = AdjustmentData {
                generation,
                ..AdjustmentData::default()
            };
        }
        let adjustments = app.global::<Adjustments>();
        adjustments.set_kind_names(ModelRc::default());
        adjustments.set_direction_names(ModelRc::default());
        adjustments.set_product_names(ModelRc::default());
        adjustments.set_lines(ModelRc::default());
        adjustments.set_recent_rows(ModelRc::default());
        adjustments.set_errors(AdjustmentErrors::default());
        adjustments.set_posted_cost("".into());
        adjustments.set_posted_value("".into());
    }

    /// Puts a new, empty adjustment on the form: today, shrinkage, one line.
    fn new_adjustment(&self, app: &AppWindow) {
        self.lock().adjustments.key.renew();
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        let adjustments = app.global::<Adjustments>();
        adjustments.set_base_currency(base.into());
        adjustments.set_date(today().into());
        adjustments.set_memo("".into());
        adjustments.set_kind_index(0);
        adjustments.set_direction_index(0);
        adjustments.set_lines(model(vec![blank_adjustment_line()]));
        adjustments.set_errors(AdjustmentErrors::default());
        self.refresh_adjustment(app);
    }

    /// Puts the loaded products and adjustments on screen, translated into the current
    /// language, keeping the products the lines point at by id.
    pub(super) fn render_adjustments(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let adjustments = app.global::<Adjustments>();
        let lines: Vec<AdjustmentRow> = adjustments.get_lines().iter().collect();
        let mut inner = self.lock();
        let data = &mut inner.adjustments;
        if !data.shown {
            return;
        }
        let chosen: Vec<Option<Uuid>> = lines
            .iter()
            .map(|line| id_at(&data.product_ids, line.product_index, 1))
            .collect();
        let products = stock_products(&data.products);
        data.product_ids = products.iter().map(|product| product.id).collect();
        let mut product_names = vec![label("choose_product")];
        product_names.extend(products.iter().map(|product| {
            SharedString::from(format!(
                "{} ({} {})",
                product.name, product.on_hand, product.unit
            ))
        }));
        let lines: Vec<AdjustmentRow> = lines
            .into_iter()
            .zip(chosen)
            .map(|(mut line, id)| {
                line.product_index = index_of(&data.product_ids, id, 1);
                line.serial_tracked = id
                    .and_then(|id| data.products.iter().find(|product| product.id == id))
                    .is_some_and(|product| product.serial_tracked);
                line
            })
            .collect();
        let recent = table_rows(
            operation_rows(&data.recent, &[])
                .into_iter()
                .map(|row| vec![row.date.into(), row.memo.into(), label(row.status_key)])
                .collect(),
        );
        drop(inner);

        adjustments.set_kind_names(model(
            ADJUSTMENT_KINDS
                .iter()
                .map(|kind| label(adjustment_kind_key(*kind)))
                .collect(),
        ));
        adjustments.set_direction_names(model(
            DIRECTIONS
                .iter()
                .map(|direction| label(direction_key(*direction)))
                .collect(),
        ));
        adjustments.set_product_names(model(product_names));
        adjustments.set_lines(model(lines));
        adjustments.set_recent_rows(recent);
        self.refresh_adjustment(app);
    }

    /// Shows what the chosen kind and direction ask for.
    fn refresh_adjustment(&self, app: &AppWindow) {
        let adjustments = app.global::<Adjustments>();
        let kind = at(&ADJUSTMENT_KINDS, adjustments.get_kind_index())
            .unwrap_or(AdjustmentKind::Shrinkage);
        let direction =
            at(&DIRECTIONS, adjustments.get_direction_index()).unwrap_or(AdjustmentDirection::Out);
        let shrinkage = kind == AdjustmentKind::Shrinkage;
        adjustments.set_shrinkage(shrinkage);
        adjustments.set_takes_value(!shrinkage && direction == AdjustmentDirection::In);
    }

    /// Whether something is typed on the form, whatever its date and its kind.
    pub(super) fn adjustment_typed(app: &AppWindow) -> bool {
        let adjustments = app.global::<Adjustments>();
        let typed = |text: SharedString| !text.trim().is_empty();
        typed(adjustments.get_memo())
            || adjustments.get_lines().iter().any(|line| {
                line.product_index > 0
                    || typed(line.quantity)
                    || typed(line.value)
                    || typed(line.serials)
            })
    }

    /// Chooses the shrinkage kind on the form. `false` when something is typed there under
    /// another kind, which stays as it is: shrinkage would give it another meaning.
    pub(super) fn choose_shrinkage(&self, app: &AppWindow) -> bool {
        let adjustments = app.global::<Adjustments>();
        if Self::adjustment_typed(app) && !adjustments.get_shrinkage() {
            return false;
        }
        adjustments.set_kind_index(0);
        self.refresh_adjustment(app);
        true
    }

    fn adjustment_edited(&self, field: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if matches!(field, "kind" | "direction") {
            self.refresh_adjustment(&app);
        }
    }

    fn add_adjustment_line(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let adjustments = app.global::<Adjustments>();
        let mut lines: Vec<AdjustmentRow> = adjustments.get_lines().iter().collect();
        if lines.len() >= MAX_LINES {
            return;
        }
        lines.push(blank_adjustment_line());
        adjustments.set_lines(model(lines));
    }

    fn remove_adjustment_line(&self, row: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let adjustments = app.global::<Adjustments>();
        let mut lines: Vec<AdjustmentRow> = adjustments.get_lines().iter().collect();
        let Some(row) = usize::try_from(row).ok().filter(|row| *row < lines.len()) else {
            return;
        };
        lines.remove(row);
        if lines.is_empty() {
            lines.push(blank_adjustment_line());
        }
        adjustments.set_lines(model(lines));
    }

    /// The user typed `text` in `field` (`quantity`, `value` or `serials`) of line `row`.
    fn edit_adjustment_line(&self, row: i32, field: &str, text: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Adjustments>().get_lines();
        let Some((row, mut line)) = row_at(&lines, row) else {
            return;
        };
        match field {
            "quantity" => {
                line.quantity = text.into();
                line.quantity_error = "".into();
            }
            "value" => {
                line.value = text.into();
                line.value_error = "".into();
            }
            "serials" => {
                line.serials = text.into();
                line.serials_error = "".into();
            }
            _ => return,
        }
        lines.set_row_data(row, line);
    }

    fn choose_adjustment_product(&self, row: i32, index: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lines = app.global::<Adjustments>().get_lines();
        let Some((row, mut line)) = row_at(&lines, row) else {
            return;
        };
        let tracked = {
            let inner = self.lock();
            let data = &inner.adjustments;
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
        lines.set_row_data(row, line);
    }

    /// The adjustment on the form.
    fn read_adjustment(&self, app: &AppWindow) -> Option<AdjustmentForm> {
        let adjustments = app.global::<Adjustments>();
        let lines: Vec<AdjustmentRow> = adjustments.get_lines().iter().collect();
        let inner = self.lock();
        let data = &inner.adjustments;
        if !data.shown {
            return None;
        }
        Some(AdjustmentForm {
            date: adjustments.get_date().into(),
            kind: at(&ADJUSTMENT_KINDS, adjustments.get_kind_index())
                .unwrap_or(AdjustmentKind::Shrinkage),
            direction: at(&DIRECTIONS, adjustments.get_direction_index())
                .unwrap_or(AdjustmentDirection::Out),
            memo: adjustments.get_memo().into(),
            lines: lines
                .iter()
                .map(|line| AdjustmentLineForm {
                    product_id: id_at(&data.product_ids, line.product_index, 1),
                    quantity: line.quantity.as_str().into(),
                    value: line.value.as_str().into(),
                    serials: if line.serial_tracked {
                        split_serials(&line.serials)
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
        })
    }

    fn show_adjustment_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let adjustments = app.global::<Adjustments>();
        adjustments.set_errors(adjustment_errors(errors));
        let lines = adjustments.get_lines();
        for row in 0..lines.row_count() {
            let Some(mut line) = lines.row_data(row) else {
                continue;
            };
            let get = |field: &str| -> SharedString {
                errors.get(&line_key(row, field)).unwrap_or_default().into()
            };
            line.product_error = get("product_id");
            line.quantity_error = get("quantity");
            line.value_error = get("value");
            line.serials_error = get("serials");
            lines.set_row_data(row, line);
        }
    }

    /// Records the adjustment on the form: `busy` guards a second click; once recorded, the
    /// cost that left the stock is shown, a new form starts and the lists reload; a refusal
    /// reloads the products (their stock may have changed), and one that comes back after the
    /// user left the screen is a toast.
    fn post_adjustment(&self) {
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
        let Some(form) = self.read_adjustment(&app) else {
            return;
        };
        let key = self.lock().adjustments.key.send();
        let products: Vec<ProductDto> = self
            .lock()
            .adjustments
            .products
            .iter()
            .filter_map(copy)
            .collect();
        self.show_adjustment_errors(&app, &FormErrors::default());
        app.global::<Adjustments>().set_posted_cost("".into());
        app.global::<Adjustments>().set_posted_value("".into());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match post_adjustment(&client, key, &form, base, &products).await {
                    Ok(posted) => Ok(posted),
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result: Result<PostedAdjustment, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let still_shown = {
                    let data = &this.lock().adjustments;
                    data.shown && data.key.is(key)
                };
                let on_screen = still_shown
                    && Screen::from_key(&app.get_current_screen()) == Some(Screen::Adjustments);
                match result {
                    Ok(posted) => {
                        app.set_warnings(warning_rows(&posted.warnings, &[]));
                        if still_shown {
                            this.new_adjustment(&app);
                            this.render_adjustments(&app);
                            let adjustments = app.global::<Adjustments>();
                            adjustments.set_posted_cost(
                                if posted.cost_base > 0 || posted.value_base == 0 {
                                    format_amount(posted.cost_base, base).into()
                                } else {
                                    SharedString::new()
                                },
                            );
                            adjustments.set_posted_value(if posted.value_base > 0 {
                                format_amount(posted.value_base, base).into()
                            } else {
                                SharedString::new()
                            });
                            if on_screen {
                                this.load_adjustments();
                            }
                        }
                    }
                    Err(Err(mut errors)) => {
                        if still_shown {
                            errors = this.lock().adjustments.key.refused(errors);
                            this.show_adjustment_errors(&app, &errors);
                        }
                        if on_screen {
                            this.load_adjustments();
                        } else {
                            let kept = still_shown.then_some(Screen::Adjustments);
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        if still_shown {
                            let errors = this.lock().adjustments.key.failed();
                            this.show_adjustment_errors(&app, &errors);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    pub(super) fn wire_fixed_assets(&self, app: &AppWindow) {
        let assets = app.global::<FixedAssets>();
        let this = self.clone();
        assets.on_edited(move |field| this.fixed_asset_edited(&field));
        let this = self.clone();
        assets.on_post(move || this.post_fixed_asset());
        let this = self.clone();
        assets.on_clear(move || {
            let stale = this.lock().fixed_assets.disposal_key.unsettled();
            this.with_window(|app| {
                if app.global::<FixedAssets>().get_disposing() {
                    this.new_disposal(app);
                } else {
                    this.new_asset(app);
                }
                this.render_fixed_assets(app);
            });
            if stale || this.staged_asset().is_some() {
                this.load_fixed_assets();
            }
        });
    }

    /// The form a corrected purchase or disposal (§7.7) waits for, if one does.
    fn staged_asset(&self) -> Option<CorrectionForm> {
        self.staged_correction(|draft| match draft {
            CorrectionDraft::Asset(_) => Some(CorrectionForm::Asset),
            CorrectionDraft::Disposal(_) => Some(CorrectionForm::Disposal),
            _ => None,
        })
    }

    /// Whether something is typed on the purchase form, whatever its dates, its rates and its way
    /// to pay.
    fn asset_typed(app: &AppWindow) -> bool {
        let assets = app.global::<FixedAssets>();
        let typed = |text: SharedString| !text.trim().is_empty();
        assets.get_contact_index() > 0
            || assets.get_category_index() > 0
            || assets.get_currency() != assets.get_base_currency()
            || typed(assets.get_name())
            || typed(assets.get_subtotal())
            || typed(assets.get_memo())
            || typed(assets.get_amount())
            || typed(assets.get_due_date())
    }

    /// Whether something is typed on the disposal form, whatever its date.
    fn disposal_typed(app: &AppWindow) -> bool {
        let assets = app.global::<FixedAssets>();
        let typed = |text: SharedString| !text.trim().is_empty();
        assets.get_asset_index() > 0
            || assets.get_outcome_index() > 0
            || typed(assets.get_price())
            || typed(assets.get_disposal_memo())
    }

    /// The purchase and the disposal, if they are typed and not recorded.
    pub(super) fn typed_assets(&self, app: &AppWindow) -> Vec<FormName> {
        [
            (CorrectionForm::Asset, OperationKind::AssetPurchase),
            (CorrectionForm::Disposal, OperationKind::AssetDisposal),
        ]
        .into_iter()
        .filter(|(form, _)| !self.asset_form_free(app, *form))
        .map(|(_, kind)| (Screen::FixedAssets, Some(kind)))
        .collect()
    }

    /// Whether a corrected purchase or disposal can go on `form`: nothing is typed there and
    /// nothing sent from there may be recorded.
    fn asset_form_free(&self, app: &AppWindow, form: CorrectionForm) -> bool {
        let inner = self.lock();
        let data = &inner.fixed_assets;
        if form == CorrectionForm::Disposal {
            !data.disposal_key.unsettled() && !Self::disposal_typed(app)
        } else {
            !data.purchase_key.unsettled() && !Self::asset_typed(app)
        }
    }

    /// A corrected purchase or disposal waits for `form`, which holds another one: the screen
    /// shows that one, with a message that asks to record or clear it first.
    fn asset_correction_waits(&self, app: &AppWindow, form: CorrectionForm) {
        let assets = app.global::<FixedAssets>();
        if !assets.get_correction_waiting() {
            assets.set_correction_waiting(true);
            assets.set_mode_index(i32::from(form == CorrectionForm::Disposal));
            self.refresh_asset(app);
            self.recheck_forms(app);
        }
    }

    /// The shell opened the screen `key`: the fixed assets screen loads the assets, the
    /// suppliers and the money accounts. Coming back keeps what was being typed.
    pub(super) fn open_fixed_assets(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::FixedAssets) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().fixed_assets.shown, true);
        if first {
            self.with_window(|app| {
                let assets = app.global::<FixedAssets>();
                assets.set_mode_index(0);
                assets.set_disposing(false);
                assets.set_has_result(false);
                self.new_asset(app);
                self.new_disposal(app);
                self.render_fixed_assets(app);
            });
        }
        self.load_fixed_assets();
    }

    fn load_fixed_assets(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.fixed_assets.generation += 1;
            inner.fixed_assets.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                tokio::try_join!(
                    client.fixed_assets(),
                    client.contacts(),
                    client.money_accounts(),
                )
                .map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().fixed_assets.generation != generation {
                    return;
                }
                match result {
                    Ok((assets, contacts, accounts)) => {
                        let staged = this.staged_asset();
                        let free = staged.is_some_and(|form| {
                            let app = this.window.upgrade();
                            app.is_some_and(|app| this.asset_form_free(&app, form))
                        });
                        let draft = free
                            .then(|| {
                                this.take_correction(|draft| {
                                    matches!(
                                        draft,
                                        CorrectionDraft::Asset(_) | CorrectionDraft::Disposal(_)
                                    )
                                })
                            })
                            .flatten();
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.fixed_assets;
                            match &draft {
                                Some(CorrectionDraft::Asset(_)) => data.purchase_key.renew(),
                                Some(CorrectionDraft::Disposal(_)) => data.disposal_key.renew(),
                                _ => {}
                            }
                            if !data.disposal_key.unsettled() {
                                data.assets = assets.fixed_assets;
                            }
                            data.contacts = contacts.contacts;
                            data.accounts = accounts.money_accounts;
                        }
                        this.with_window(|app| {
                            this.render_fixed_assets(app);
                            match staged {
                                Some(form) if !free => this.asset_correction_waits(app, form),
                                _ => app.global::<FixedAssets>().set_correction_waiting(false),
                            }
                            match draft {
                                Some(CorrectionDraft::Asset(form)) => {
                                    this.put_asset(app, &form);
                                    this.correction_on_form(
                                        CorrectionForm::Asset,
                                        Screen::FixedAssets,
                                    );
                                }
                                Some(CorrectionDraft::Disposal(form)) => {
                                    this.put_disposal(app, &form);
                                    this.correction_on_form(
                                        CorrectionForm::Disposal,
                                        Screen::FixedAssets,
                                    );
                                }
                                _ => {}
                            }
                        });
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Puts the asset purchase `form`, a corrected one (§7.7), on the purchase form, its
    /// drop-downs by id (one no longer offered shows the first entry, and a warning names it); a
    /// later rate suggestion never replaces its rate.
    fn put_asset(&self, app: &AppWindow, form: &AssetForm) {
        let assets = app.global::<FixedAssets>();
        let (contact_index, account_index, tax_index, changed) = {
            let mut inner = self.lock();
            let data = &mut inner.fixed_assets;
            if !data.shown {
                return;
            }
            data.rate.typed();
            let account = match &form.payment {
                PaymentForm::Cash {
                    money_account_id, ..
                } => *money_account_id,
                PaymentForm::Credit { .. } => None,
            };
            let gone = |ids: &[Uuid], id: Option<Uuid>| id.is_some_and(|id| !ids.contains(&id));
            let mut changed = Vec::new();
            if gone(&data.contact_ids, form.contact_id) {
                changed.push("contact");
            }
            if gone(&data.account_ids, account) {
                changed.push("account");
            }
            if !data.taxes.contains(&form.tax) {
                changed.push("tax");
            }
            (
                index_of(&data.contact_ids, form.contact_id, 1),
                index_of(&data.account_ids, account, 0),
                position(&data.taxes, &form.tax),
                changed,
            )
        };
        assets.set_mode_index(0);
        assets.set_has_result(false);
        assets.set_date(form.date.as_str().into());
        assets.set_currency(form.currency.as_str().into());
        assets.set_rate(form.rate.as_str().into());
        assets.set_memo(form.memo.as_str().into());
        assets.set_contact_index(contact_index);
        match &form.payment {
            PaymentForm::Cash { amount, .. } => {
                assets.set_payment_index(0);
                assets.set_account_index(account_index);
                assets.set_amount(amount.as_str().into());
                assets.set_due_date("".into());
            }
            PaymentForm::Credit { due_date } => {
                assets.set_payment_index(1);
                assets.set_account_index(0);
                assets.set_amount("".into());
                assets.set_due_date(due_date.as_str().into());
            }
        }
        assets.set_name(form.name.as_str().into());
        assets.set_category_index(position(AssetCategory::ALL, &form.category));
        assets.set_subtotal(form.subtotal.as_str().into());
        assets.set_tax_index(tax_index);
        assets.set_annual_rate(form.annual_rate.as_str().into());
        assets.set_in_service_date(form.in_service_date.as_str().into());
        assets.set_errors(AssetErrors::default());
        self.refresh_asset(app);
        self.warn_correction_changed(app, &changed);
    }

    /// Puts the disposal `form`, a corrected one (§7.7), on the disposal form, its drop-downs
    /// by id (one no longer offered shows the first entry, and a warning names it).
    fn put_disposal(&self, app: &AppWindow, form: &DisposalForm) {
        let assets = app.global::<FixedAssets>();
        let (asset_index, proceeds_index, tax_index, changed) = {
            let inner = self.lock();
            let data = &inner.fixed_assets;
            if !data.shown {
                return;
            }
            let gone = |ids: &[Uuid], id: Option<Uuid>| id.is_some_and(|id| !ids.contains(&id));
            let mut changed = Vec::new();
            if gone(&data.asset_ids, form.asset_id) {
                changed.push("asset");
            }
            if form.sold && gone(&data.proceeds_ids, form.money_account_id) {
                changed.push("account");
            }
            if form.sold && !data.taxes.contains(&form.tax) {
                changed.push("tax");
            }
            (
                index_of(&data.asset_ids, form.asset_id, 1),
                index_of(&data.proceeds_ids, form.money_account_id, 0),
                position(&data.taxes, &form.tax),
                changed,
            )
        };
        assets.set_mode_index(1);
        assets.set_has_result(false);
        assets.set_asset_index(asset_index);
        assets.set_disposal_date(form.date.as_str().into());
        assets.set_outcome_index(if form.sold { 0 } else { 1 });
        assets.set_proceeds_index(proceeds_index);
        assets.set_price(form.price.as_str().into());
        assets.set_disposal_tax_index(tax_index);
        assets.set_disposal_memo(form.memo.as_str().into());
        assets.set_disposal_errors(DisposalErrors::default());
        self.refresh_asset(app);
        self.warn_correction_changed(app, &changed);
    }

    pub(super) fn leave_fixed_assets(&self) {
        let mut inner = self.lock();
        inner.fixed_assets.generation += 1;
        inner.fixed_assets.rate.pause();
    }

    /// The session ended by itself: what is typed stays, and no answer will come for it.
    pub(super) fn suspend_fixed_assets(&self, app: &AppWindow) {
        self.leave_fixed_assets();
        let (purchase, disposal) = {
            let data = &mut self.lock().fixed_assets;
            (
                data.purchase_key.interrupted(),
                data.disposal_key.interrupted(),
            )
        };
        let assets = app.global::<FixedAssets>();
        if let Some(errors) = purchase {
            assets.set_errors(asset_errors(&errors));
        }
        if let Some(errors) = disposal {
            assets.set_disposal_errors(disposal_errors(&errors));
        }
    }

    pub(super) fn reset_fixed_assets(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.fixed_assets;
            let generation = data.generation + 1;
            let mut rate = std::mem::take(&mut data.rate);
            rate.invalidate();
            *data = AssetData {
                generation,
                rate,
                ..AssetData::default()
            };
        }
        let assets = app.global::<FixedAssets>();
        assets.set_mode_names(ModelRc::default());
        assets.set_mode_index(0);
        assets.set_disposing(false);
        assets.set_contact_names(ModelRc::default());
        assets.set_payment_names(ModelRc::default());
        assets.set_account_names(ModelRc::default());
        assets.set_category_names(ModelRc::default());
        assets.set_tax_names(ModelRc::default());
        assets.set_asset_names(ModelRc::default());
        assets.set_outcome_names(ModelRc::default());
        assets.set_proceeds_names(ModelRc::default());
        assets.set_asset_rows(ModelRc::default());
        assets.set_errors(AssetErrors::default());
        assets.set_disposal_errors(DisposalErrors::default());
        assets.set_has_result(false);
        assets.set_correction_waiting(false);
    }

    /// Puts a new asset purchase on the form: today, in the base currency, on credit, a
    /// computer at its suggested rate, in service today.
    fn new_asset(&self, app: &AppWindow) {
        self.correction_left_form(CorrectionForm::Asset);
        {
            let data = &mut self.lock().fixed_assets;
            data.purchase_key.renew();
            data.rate.invalidate();
        }
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        let assets = app.global::<FixedAssets>();
        assets.set_base_currency(base.into());
        assets.set_date(today().into());
        assets.set_currency(base.into());
        assets.set_foreign(false);
        assets.set_rate("".into());
        assets.set_memo("".into());
        assets.set_contact_index(0);
        assets.set_payment_index(1);
        assets.set_cash(false);
        assets.set_account_index(0);
        assets.set_amount("".into());
        assets.set_amount_currency("".into());
        assets.set_due_date("".into());
        assets.set_name("".into());
        assets.set_category_index(0);
        assets.set_subtotal("".into());
        assets.set_tax_index(0);
        assets.set_annual_rate(suggested_rate(AssetCategory::ALL[0]).into());
        assets.set_in_service_date(today().into());
        assets.set_errors(AssetErrors::default());
        assets.set_correction_waiting(false);
    }

    /// Puts a new disposal on the form: today, sold, no asset chosen yet ("Choose an asset").
    fn new_disposal(&self, app: &AppWindow) {
        self.correction_left_form(CorrectionForm::Disposal);
        self.lock().fixed_assets.disposal_key.renew();
        let assets = app.global::<FixedAssets>();
        assets.set_asset_index(0);
        assets.set_disposal_date(today().into());
        assets.set_outcome_index(0);
        assets.set_sold(true);
        assets.set_proceeds_index(0);
        assets.set_price("".into());
        assets.set_disposal_tax_index(0);
        assets.set_disposal_memo("".into());
        assets.set_disposal_errors(DisposalErrors::default());
        assets.set_correction_waiting(false);
    }

    /// Puts the loaded assets, suppliers and accounts on screen, translated into the current
    /// language, keeping what the drop-downs point at by id. A warning names what a typed form
    /// could not keep.
    pub(super) fn render_fixed_assets(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let assets = app.global::<FixedAssets>();
        let (base, vat_rates) = {
            let inner = self.lock();
            match inner.session.as_ref() {
                Some(session) => (
                    Some(session.settings.base_currency),
                    session.settings.vat_rates_bp.clone(),
                ),
                None => (None, Vec::new()),
            }
        };
        let mut inner = self.lock();
        let data = &mut inner.fixed_assets;
        if !data.shown {
            return;
        }
        let contact = id_at(&data.contact_ids, assets.get_contact_index(), 1);
        let account = id_at(&data.account_ids, assets.get_account_index(), 0);
        let proceeds = id_at(&data.proceeds_ids, assets.get_proceeds_index(), 0);
        let asset = id_at(&data.asset_ids, assets.get_asset_index(), 1);
        let tax = at(&data.taxes, assets.get_tax_index());
        let disposal_tax = at(&data.taxes, assets.get_disposal_tax_index());

        data.taxes = TaxChoice::choices(&vat_rates);
        let suppliers: Vec<&ContactDto> = data
            .contacts
            .iter()
            .filter(|contact| {
                contact.active
                    && matches!(
                        contact.kind,
                        gridflow_store::ContactKind::Supplier | gridflow_store::ContactKind::Both
                    )
            })
            .collect();
        data.contact_ids = suppliers.iter().map(|contact| contact.id).collect();
        let mut contact_names = vec![label("no_contact")];
        contact_names.extend(suppliers.iter().map(|contact| contact.name.as_str().into()));
        let active: Vec<&MoneyAccountDto> = data.accounts.iter().filter(|a| a.active).collect();
        data.account_ids = active.iter().map(|account| account.id).collect();
        let account_names: Vec<SharedString> = active
            .iter()
            .map(|account| format!("{} ({})", account.name, account.currency.code()).into())
            .collect();
        let in_base: Vec<&&MoneyAccountDto> = active
            .iter()
            .filter(|account| Some(account.currency) == base)
            .collect();
        data.proceeds_ids = in_base.iter().map(|account| account.id).collect();
        let proceeds_names: Vec<SharedString> = in_base
            .iter()
            .map(|account| account.name.as_str().into())
            .collect();
        let disposable: Vec<&FixedAssetDto> = data
            .assets
            .iter()
            .filter(|asset| asset.status == gridflow_store::AssetStatus::Active)
            .collect();
        data.asset_ids = disposable.iter().map(|asset| asset.id).collect();
        let mut asset_names = vec![label("choose_asset")];
        asset_names.extend(disposable.iter().map(|asset| asset.name.as_str().into()));
        let tax_names: Vec<SharedString> = data
            .taxes
            .iter()
            .map(|tax| match tax {
                TaxChoice::Rate(bp) => format!("{}%", format_percent_bp(*bp)).into(),
                TaxChoice::Exempt => label("exempt"),
            })
            .collect();
        let rows = table_rows(
            data.assets
                .iter()
                .map(|asset| {
                    let money = |amount: i64| -> SharedString {
                        base.map(|base| format_amount(amount, base))
                            .unwrap_or_default()
                            .into()
                    };
                    vec![
                        asset.name.as_str().into(),
                        label(asset.category.key()),
                        money(asset.cost_base),
                        money(asset.accumulated_base),
                        money(asset.book_value_base),
                        format!("{}%", format_percent_bp(asset.annual_rate_bp)).into(),
                        asset.in_service_date.to_string().into(),
                        label(asset.status.key()),
                    ]
                })
                .collect(),
        );
        let indices = (
            index_of(&data.contact_ids, contact, 1),
            index_of(&data.account_ids, account, 0),
            index_of(&data.proceeds_ids, proceeds, 0),
            index_of(&data.asset_ids, asset, 1),
            tax.map_or(0, |tax| position(&data.taxes, &tax)),
            disposal_tax.map_or(0, |tax| position(&data.taxes, &tax)),
        );
        let gone = |ids: &[Uuid], id: Option<Uuid>| id.is_some_and(|id| !ids.contains(&id));
        let no_tax = |tax: Option<TaxChoice>| tax.is_some_and(|tax| !data.taxes.contains(&tax));
        let (buying, disposing) = (Self::asset_typed(app), Self::disposal_typed(app));
        let selling = disposing && assets.get_sold();
        let account = (buying && assets.get_cash() && gone(&data.account_ids, account))
            || (selling && gone(&data.proceeds_ids, proceeds));
        let changed: Vec<&str> = [
            ("contact", buying && gone(&data.contact_ids, contact)),
            ("account", account),
            (
                "tax",
                buying && no_tax(tax) || selling && no_tax(disposal_tax),
            ),
            ("asset", gone(&data.asset_ids, asset)),
        ]
        .into_iter()
        .filter_map(|(part, gone)| gone.then_some(part))
        .collect();
        drop(inner);

        assets.set_mode_names(model(vec![label("buy_asset"), label("dispose_asset")]));
        assets.set_contact_names(model(contact_names));
        assets.set_contact_index(indices.0);
        assets.set_payment_names(model(PAYMENT_KEYS.iter().map(|key| label(key)).collect()));
        assets.set_account_names(model(account_names));
        assets.set_account_index(indices.1);
        assets.set_category_names(model(
            AssetCategory::ALL
                .iter()
                .map(|category| label(category.key()))
                .collect(),
        ));
        assets.set_tax_names(model(tax_names));
        assets.set_tax_index(indices.4);
        assets.set_disposal_tax_index(indices.5);
        assets.set_outcome_names(model(vec![label("sold"), label("written_off")]));
        assets.set_proceeds_names(model(proceeds_names));
        assets.set_proceeds_index(indices.2);
        assets.set_asset_names(model(asset_names));
        assets.set_asset_index(indices.3);
        assets.set_asset_rows(rows);
        self.refresh_asset(app);
        self.warn_form_changed(app, &changed);
    }

    /// The document currency typed on the purchase form, if it is one.
    fn asset_currency(app: &AppWindow) -> Option<Currency> {
        Currency::parse(
            &app.global::<FixedAssets>()
                .get_currency()
                .trim()
                .to_uppercase(),
        )
        .ok()
    }

    /// Shows the fields the purchase asks for: the rate of a foreign currency, the amount paid
    /// from an account in another currency.
    fn refresh_asset(&self, app: &AppWindow) {
        let assets = app.global::<FixedAssets>();
        let base = self.base_currency();
        let currency = Self::asset_currency(app);
        assets.set_foreign(currency.is_some() && currency != base);
        let cash = assets.get_payment_index() == 0;
        assets.set_cash(cash);
        let account = {
            let inner = self.lock();
            let data = &inner.fixed_assets;
            id_at(&data.account_ids, assets.get_account_index(), 0)
                .and_then(|id| data.accounts.iter().find(|account| account.id == id))
                .map(|account| account.currency)
        };
        let amount_currency = match (cash, account, currency) {
            (true, Some(account), Some(currency)) if account != currency => account.code(),
            _ => "",
        };
        assets.set_amount_currency(amount_currency.into());
        assets.set_disposing(assets.get_mode_index() == 1);
        assets.set_sold(assets.get_outcome_index() == 0);
    }

    fn fixed_asset_edited(&self, field: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let assets = app.global::<FixedAssets>();
        if field == "category"
            && let Some(category) = at(AssetCategory::ALL, assets.get_category_index())
        {
            assets.set_annual_rate(suggested_rate(category).into());
        }
        if field == "mode" {
            let (purchase, disposal) = {
                let inner = self.lock();
                let data = &inner.fixed_assets;
                (
                    data.purchase_key.mark(FormErrors::default()),
                    data.disposal_key.mark(FormErrors::default()),
                )
            };
            assets.set_errors(asset_errors(&purchase));
            assets.set_disposal_errors(disposal_errors(&disposal));
        }
        self.refresh_asset(&app);
        if field == "mode" {
            self.recheck_forms(&app);
        }
        match field {
            "rate" => self.lock().fixed_assets.rate.typed(),
            "currency" | "date" => self.ask_for_asset_rate(&app),
            _ => {}
        }
    }

    /// The purchase's currency or date changed: an untouched suggestion for the old ones is
    /// emptied, and for a foreign currency with no rate typed the FIX of the date is suggested
    /// (§7.2). It stays editable; an answer that comes back after the user typed a rate, changed
    /// the currency or date again, or left the screen is dropped.
    fn ask_for_asset_rate(&self, app: &AppWindow) {
        let assets = app.global::<FixedAssets>();
        let (request, shown) = {
            let mut inner = self.lock();
            let data = &mut inner.fixed_assets;
            (data.rate.ask(), data.shown)
        };
        if request.clear_suggestion {
            assets.set_rate("".into());
        }
        let Some(currency) = Self::asset_currency(app) else {
            return;
        };
        let date = NaiveDate::parse_from_str(assets.get_date().trim(), "%Y-%m-%d");
        let (true, Ok(date), true) = (shown, date, Some(currency) != self.base_currency()) else {
            return;
        };
        if !assets.get_rate().trim().is_empty() {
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
                    let assets = app.global::<FixedAssets>();
                    let field = assets.get_rate();
                    let accepted = {
                        let mut inner = this.lock();
                        let data = &mut inner.fixed_assets;
                        data.shown && data.rate.accept(request.ticket, &field)
                    };
                    if accepted {
                        assets.set_rate(rate.into());
                    }
                });
            },
        );
    }

    fn read_asset(&self, app: &AppWindow) -> Option<AssetForm> {
        let assets = app.global::<FixedAssets>();
        let inner = self.lock();
        let data = &inner.fixed_assets;
        if !data.shown {
            return None;
        }
        let payment = if assets.get_cash() {
            PaymentForm::Cash {
                money_account_id: id_at(&data.account_ids, assets.get_account_index(), 0),
                amount: assets.get_amount().into(),
            }
        } else {
            PaymentForm::Credit {
                due_date: assets.get_due_date().into(),
            }
        };
        Some(AssetForm {
            date: assets.get_date().into(),
            contact_id: id_at(&data.contact_ids, assets.get_contact_index(), 1),
            currency: assets.get_currency().into(),
            rate: if assets.get_foreign() {
                assets.get_rate().into()
            } else {
                String::new()
            },
            memo: assets.get_memo().into(),
            payment,
            name: assets.get_name().into(),
            category: at(AssetCategory::ALL, assets.get_category_index())
                .unwrap_or(AssetCategory::Other),
            subtotal: assets.get_subtotal().into(),
            tax: at(&data.taxes, assets.get_tax_index()).unwrap_or(TaxChoice::Exempt),
            annual_rate: assets.get_annual_rate().into(),
            in_service_date: assets.get_in_service_date().into(),
        })
    }

    fn read_disposal(&self, app: &AppWindow) -> Option<DisposalForm> {
        let assets = app.global::<FixedAssets>();
        let inner = self.lock();
        let data = &inner.fixed_assets;
        if !data.shown {
            return None;
        }
        Some(DisposalForm {
            asset_id: id_at(&data.asset_ids, assets.get_asset_index(), 1),
            date: assets.get_disposal_date().into(),
            memo: assets.get_disposal_memo().into(),
            sold: assets.get_sold(),
            money_account_id: id_at(&data.proceeds_ids, assets.get_proceeds_index(), 0),
            price: assets.get_price().into(),
            tax: at(&data.taxes, assets.get_disposal_tax_index()).unwrap_or(TaxChoice::Exempt),
        })
    }

    /// Records the purchase or the disposal on the form, like the other screens: `busy` guards
    /// a second click; a disposal shows the gain or loss the API booked; a new form starts and
    /// the list reloads; a refusal reloads the list too, and one that comes back after the user
    /// left the screen is a toast. While a disposal is or may be recorded, a reload leaves the
    /// assets alone, so that a retry sends the same one.
    fn post_fixed_asset(&self) {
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
        let assets = app.global::<FixedAssets>();
        let disposing = assets.get_disposing();
        let (purchase, disposal) = if disposing {
            (None, self.read_disposal(&app))
        } else {
            (self.read_asset(&app), None)
        };
        if purchase.is_none() && disposal.is_none() {
            return;
        }
        let (key, accounts, asset_name) = {
            let mut inner = self.lock();
            let data = &mut inner.fixed_assets;
            let key = if disposing {
                data.disposal_key.send()
            } else {
                data.purchase_key.send()
            };
            let name = disposal
                .as_ref()
                .and_then(|form| form.asset_id)
                .and_then(|id| data.assets.iter().find(|asset| asset.id == id))
                .map(|asset| asset.name.clone())
                .unwrap_or_default();
            (
                key,
                data.accounts.iter().filter_map(copy).collect::<Vec<_>>(),
                name,
            )
        };
        if disposing {
            assets.set_disposal_errors(DisposalErrors::default());
        } else {
            assets.set_errors(AssetErrors::default());
        }
        assets.set_has_result(false);
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let posted = match (&purchase, &disposal) {
                    (Some(form), _) => post_asset(&client, key, form, base, &accounts)
                        .await
                        .map(|posted| (posted.warnings, None)),
                    (_, Some(form)) => post_disposal(&client, key, form, base, &accounts)
                        .await
                        .map(|posted| {
                            (
                                posted.warnings,
                                Some((posted.gain_or_loss, posted.depreciation_months)),
                            )
                        }),
                    (None, None) => unreachable!("one form was read"),
                };
                match posted {
                    Ok(posted) => Ok((posted, accounts)),
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let (shown, same) = {
                    let data = &this.lock().fixed_assets;
                    let form = if disposing {
                        &data.disposal_key
                    } else {
                        &data.purchase_key
                    };
                    (data.shown, form.is(key))
                };
                let on_screen = shown
                    && Screen::from_key(&app.get_current_screen()) == Some(Screen::FixedAssets);
                let answered = |answer: &mut dyn FnMut(&mut FormKey) -> FormErrors| {
                    let errors = {
                        let data = &mut this.lock().fixed_assets;
                        answer(if disposing {
                            &mut data.disposal_key
                        } else {
                            &mut data.purchase_key
                        })
                    };
                    let assets = app.global::<FixedAssets>();
                    if disposing {
                        assets.set_disposal_errors(disposal_errors(&errors));
                    } else {
                        assets.set_errors(asset_errors(&errors));
                    }
                    errors
                };
                let assets = app.global::<FixedAssets>();
                match result {
                    Ok(((warnings, result), accounts)) => {
                        app.set_warnings(warning_rows(&warnings, &accounts));
                        if same {
                            match result {
                                Some((gain, months)) => {
                                    this.new_disposal(&app);
                                    assets.set_has_result(true);
                                    assets.set_result_gain(gain >= 0);
                                    assets.set_result_amount(
                                        format_amount(gain.saturating_abs(), base).into(),
                                    );
                                    assets.set_result_asset(asset_name.as_str().into());
                                    assets.set_result_months(
                                        i32::try_from(months).unwrap_or(i32::MAX),
                                    );
                                }
                                None => this.new_asset(&app),
                            }
                            this.render_fixed_assets(&app);
                        }
                        if on_screen {
                            this.load_fixed_assets();
                        }
                    }
                    Err(Err(mut errors)) => {
                        if same {
                            errors =
                                answered(&mut |form| form.refused(std::mem::take(&mut errors)));
                        }
                        if on_screen && same {
                            this.load_fixed_assets();
                        } else {
                            let kept = same.then_some(Screen::FixedAssets);
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        if same {
                            answered(&mut FormKey::failed);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    pub(super) fn wire_opening(&self, app: &AppWindow) {
        let wizard = app.global::<OpeningWizard>();
        let this = self.clone();
        wizard.on_edited(move |field| {
            this.with_window(|app| app.global::<OpeningWizard>().set_posted(false));
            if field == "date" {
                this.opening_date_changed();
            }
        });
        let this = self.clone();
        wizard.on_go(move |step| this.go_to_opening_step(step));
        let this = self.clone();
        wizard.on_add_line(move |list| this.add_opening_line(&list));
        let this = self.clone();
        wizard.on_remove_line(move |list, row| this.remove_opening_line(&list, row));
        let this = self.clone();
        wizard.on_edit_line(move |list, row, field, text| {
            this.edit_opening_line(&list, row, &field, &text);
        });
        let this = self.clone();
        wizard.on_choose_line(move |list, row, field, index| {
            this.choose_opening_line(&list, row, &field, index);
        });
        let this = self.clone();
        wizard.on_post(move || this.post_opening());
        let this = self.clone();
        wizard.on_clear(move || {
            this.with_window(|app| {
                this.new_opening(app);
                this.render_opening(app);
            });
        });
    }

    /// The shell opened the screen `key`: the opening wizard loads the accounts, products and
    /// contacts. Coming back keeps the draft and its step.
    pub(super) fn open_opening(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Opening) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().opening.shown, true);
        if first {
            self.with_window(|app| {
                self.new_opening(app);
                self.render_opening(app);
            });
        }
        self.load_opening();
    }

    fn load_opening(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.opening.generation += 1;
            inner.opening.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                tokio::try_join!(
                    client.money_accounts(),
                    client.products(),
                    client.contacts(),
                )
                .map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().opening.generation != generation {
                    return;
                }
                match result {
                    Ok((accounts, products, contacts)) => {
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.opening;
                            data.accounts = accounts.money_accounts;
                            data.products = products.products;
                            data.contacts = contacts.contacts;
                        }
                        this.with_window(|app| this.render_opening(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    pub(super) fn leave_opening(&self) {
        let mut inner = self.lock();
        inner.opening.generation += 1;
        inner.opening.rate_epoch += 1;
    }

    /// The session ended by itself: what is typed stays, and no answer will come for it.
    pub(super) fn suspend_opening(&self, app: &AppWindow) {
        self.leave_opening();
        let errors = self.lock().opening.key.interrupted();
        if let Some(errors) = errors {
            self.show_opening_errors(app, &errors);
        }
    }

    pub(super) fn reset_opening(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.opening;
            let (generation, rate_epoch) = (data.generation + 1, data.rate_epoch + 1);
            *data = OpeningData {
                generation,
                rate_epoch,
                ..OpeningData::default()
            };
        }
        let wizard = app.global::<OpeningWizard>();
        wizard.set_step(0);
        wizard.set_account_names(ModelRc::default());
        wizard.set_product_names(ModelRc::default());
        wizard.set_contact_names(ModelRc::default());
        wizard.set_item_kind_names(ModelRc::default());
        wizard.set_category_names(ModelRc::default());
        wizard.set_currency_names(ModelRc::default());
        wizard.set_money(ModelRc::default());
        wizard.set_stock(ModelRc::default());
        wizard.set_items(ModelRc::default());
        wizard.set_assets(ModelRc::default());
        wizard.set_step_errors(ModelRc::default());
        wizard.set_errors(OpeningErrors::default());
        wizard.set_exists(false);
        wizard.set_posted(false);
    }

    /// Whether something is typed on the wizard, whatever its date.
    pub(super) fn opening_typed(&self, app: &AppWindow) -> bool {
        self.read_opening(app).is_some_and(|form| {
            !form.memo.trim().is_empty()
                || form.money.iter().any(|line| !line.is_blank())
                || form.stock.iter().any(|line| !line.is_blank())
                || form.open_items.iter().any(|line| !line.is_blank())
                || form.assets.iter().any(|line| !line.is_blank())
        })
    }

    fn blank_item_line(&self) -> OpeningItemLine {
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        OpeningItemLine {
            currency: base.into(),
            ..OpeningItemLine::default()
        }
    }

    fn blank_asset_line() -> OpeningAssetLine {
        OpeningAssetLine {
            annual_rate: suggested_rate(AssetCategory::ALL[0]).into(),
            ..OpeningAssetLine::default()
        }
    }

    /// Puts a new opening on the wizard: its default date (§7.7), one blank line per step, the
    /// first step.
    fn new_opening(&self, app: &AppWindow) {
        let (base, closed_through) = {
            let mut inner = self.lock();
            inner.opening.key.renew();
            inner.opening.rate_epoch += 1;
            match inner.session.as_ref() {
                Some(session) => (
                    session.settings.base_currency.code(),
                    session.settings.closed_through,
                ),
                None => ("", None),
            }
        };
        let date = today()
            .parse()
            .ok()
            .and_then(|today| default_opening_date(closed_through, today))
            .map(|date: NaiveDate| date.to_string())
            .unwrap_or_default();
        let wizard = app.global::<OpeningWizard>();
        wizard.set_base_currency(base.into());
        wizard.set_step(0);
        wizard.set_date(date.into());
        wizard.set_memo("".into());
        wizard.set_money(model(vec![OpeningMoneyLine::default()]));
        wizard.set_stock(model(vec![OpeningStockLine::default()]));
        wizard.set_items(model(vec![self.blank_item_line()]));
        wizard.set_assets(model(vec![Self::blank_asset_line()]));
        wizard.set_step_errors(model(vec![false; 4]));
        wizard.set_errors(OpeningErrors::default());
        wizard.set_exists(false);
        wizard.set_posted(false);
    }

    /// Puts the loaded accounts, products and contacts on the wizard, translated into the
    /// current language, keeping what each line's drop-downs point at by id. A warning names what
    /// the lines could not keep.
    pub(super) fn render_opening(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let wizard = app.global::<OpeningWizard>();
        let base = self.base_currency();
        let money: Vec<OpeningMoneyLine> = wizard.get_money().iter().collect();
        let stock: Vec<OpeningStockLine> = wizard.get_stock().iter().collect();
        let items: Vec<OpeningItemLine> = wizard.get_items().iter().collect();
        let mut inner = self.lock();
        let data = &mut inner.opening;
        if !data.shown {
            return;
        }
        let accounts_chosen: Vec<Option<Uuid>> = money
            .iter()
            .map(|line| id_at(&data.account_ids, line.account_index, 1))
            .collect();
        let products_chosen: Vec<Option<Uuid>> = stock
            .iter()
            .map(|line| id_at(&data.product_ids, line.product_index, 1))
            .collect();
        let contacts_chosen: Vec<Option<Uuid>> = items
            .iter()
            .map(|line| id_at(&data.contact_ids, line.contact_index, 1))
            .collect();

        let accounts: Vec<&MoneyAccountDto> = data.accounts.iter().filter(|a| a.active).collect();
        data.account_ids = accounts.iter().map(|account| account.id).collect();
        let mut account_names = vec![label("choose_account")];
        account_names.extend(accounts.iter().map(|account| {
            SharedString::from(format!("{} ({})", account.name, account.currency.code()))
        }));
        let products = stock_products(&data.products);
        data.product_ids = products.iter().map(|product| product.id).collect();
        let mut product_names = vec![label("choose_product")];
        product_names.extend(products.iter().map(|product| product.name.as_str().into()));
        let contacts: Vec<&ContactDto> = data.contacts.iter().filter(|c| c.active).collect();
        data.contact_ids = contacts.iter().map(|contact| contact.id).collect();
        let mut contact_names = vec![label("choose_contact")];
        contact_names.extend(contacts.iter().map(|contact| contact.name.as_str().into()));

        let gone = |chosen: &[Option<Uuid>], ids: &[Uuid]| {
            chosen.iter().flatten().any(|id| !ids.contains(id))
        };
        let changed: Vec<&str> = [
            ("account", gone(&accounts_chosen, &data.account_ids)),
            ("product", gone(&products_chosen, &data.product_ids)),
            ("contact", gone(&contacts_chosen, &data.contact_ids)),
        ]
        .into_iter()
        .filter_map(|(part, gone)| gone.then_some(part))
        .collect();
        let money: Vec<OpeningMoneyLine> = money
            .into_iter()
            .zip(accounts_chosen)
            .map(|(mut line, id)| {
                line.account_index = index_of(&data.account_ids, id, 1);
                let currency = id
                    .and_then(|id| data.accounts.iter().find(|account| account.id == id))
                    .map(|account| account.currency);
                line.currency = currency.map(|c| c.code()).unwrap_or("").into();
                line.foreign = currency.is_some() && currency != base;
                line
            })
            .collect();
        let stock: Vec<OpeningStockLine> = stock
            .into_iter()
            .zip(products_chosen)
            .map(|(mut line, id)| {
                line.product_index = index_of(&data.product_ids, id, 1);
                line.serial_tracked = id
                    .and_then(|id| data.products.iter().find(|product| product.id == id))
                    .is_some_and(|product| product.serial_tracked);
                line
            })
            .collect();
        let currencies = item_currencies(base);
        let items: Vec<OpeningItemLine> = items
            .into_iter()
            .zip(contacts_chosen)
            .map(|(mut line, id)| {
                line.contact_index = index_of(&data.contact_ids, id, 1);
                line.currency_index =
                    Currency::parse(&line.currency).map_or(0, |c| position(&currencies, &c));
                line
            })
            .collect();
        drop(inner);

        wizard.set_account_names(model(account_names));
        wizard.set_product_names(model(product_names));
        wizard.set_contact_names(model(contact_names));
        wizard.set_item_kind_names(model(
            ITEM_KINDS
                .iter()
                .map(|kind| label(item_kind_key(*kind)))
                .collect(),
        ));
        wizard.set_category_names(model(
            AssetCategory::ALL
                .iter()
                .map(|category| label(category.key()))
                .collect(),
        ));
        wizard.set_currency_names(model(
            currencies
                .iter()
                .map(|currency| currency.code().into())
                .collect(),
        ));
        wizard.set_money(model(money));
        wizard.set_stock(model(stock));
        wizard.set_items(model(items));
        self.warn_form_changed(app, &changed);
    }

    /// The opening on the wizard, all four steps.
    fn read_opening(&self, app: &AppWindow) -> Option<OpeningForm> {
        let wizard = app.global::<OpeningWizard>();
        let base = self.base_currency();
        let inner = self.lock();
        let data = &inner.opening;
        if !data.shown {
            return None;
        }
        Some(OpeningForm {
            date: wizard.get_date().into(),
            memo: wizard.get_memo().into(),
            money: wizard
                .get_money()
                .iter()
                .map(|line| OpeningMoneyForm {
                    money_account_id: id_at(&data.account_ids, line.account_index, 1),
                    amount: line.amount.as_str().into(),
                    rate: if line.foreign {
                        line.rate.as_str().into()
                    } else {
                        String::new()
                    },
                })
                .collect(),
            stock: wizard
                .get_stock()
                .iter()
                .map(|line| OpeningStockForm {
                    product_id: id_at(&data.product_ids, line.product_index, 1),
                    quantity: line.quantity.as_str().into(),
                    cost: line.cost.as_str().into(),
                    serials: if line.serial_tracked {
                        split_serials(&line.serials)
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
            open_items: wizard
                .get_items()
                .iter()
                .map(|line| {
                    let foreign = Currency::parse(&line.currency.trim().to_uppercase())
                        .ok()
                        .is_some_and(|currency| Some(currency) != base);
                    OpeningItemForm {
                        kind: at(&ITEM_KINDS, line.kind_index).unwrap_or(OpenItemKind::Receivable),
                        contact_id: id_at(&data.contact_ids, line.contact_index, 1),
                        currency: line.currency.as_str().into(),
                        amount: line.amount.as_str().into(),
                        rate: if foreign {
                            line.rate.as_str().into()
                        } else {
                            String::new()
                        },
                        vat_pending: line.vat.as_str().into(),
                        due_date: line.due_date.as_str().into(),
                    }
                })
                .collect(),
            assets: wizard
                .get_assets()
                .iter()
                .map(|line| OpeningAssetForm {
                    name: line.name.as_str().into(),
                    category: at(AssetCategory::ALL, line.category_index)
                        .unwrap_or(AssetCategory::Other),
                    cost: line.cost.as_str().into(),
                    annual_rate: line.annual_rate.as_str().into(),
                    in_service_date: line.in_service_date.as_str().into(),
                    accumulated: line.accumulated.as_str().into(),
                })
                .collect(),
        })
    }

    /// Moves the wizard to `step`; the summary counts the balances and points at the steps that
    /// still have errors.
    fn go_to_opening_step(&self, step: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let wizard = app.global::<OpeningWizard>();
        let step = step.clamp(0, SUMMARY_STEP);
        wizard.set_step(step);
        if step != SUMMARY_STEP {
            return;
        }
        let Some(base) = self.base_currency() else {
            return;
        };
        let Some(form) = self.read_opening(&app) else {
            return;
        };
        let summary = form.summary();
        let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
        wizard.set_money_count(count(summary.money));
        wizard.set_stock_count(count(summary.stock));
        wizard.set_receivable_count(count(summary.receivables));
        wizard.set_payable_count(count(summary.payables));
        wizard.set_asset_count(count(summary.assets));
        let errors = {
            let inner = self.lock();
            let data = &inner.opening;
            form.to_request(base, &data.accounts, &data.products)
                .err()
                .unwrap_or_default()
        };
        self.show_opening_errors(&app, &errors);
    }

    fn add_opening_line(&self, list: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let wizard = app.global::<OpeningWizard>();
        match list {
            "money" => push_line(&wizard.get_money(), OpeningMoneyLine::default(), |m| {
                wizard.set_money(m);
            }),
            "stock" => push_line(&wizard.get_stock(), OpeningStockLine::default(), |m| {
                wizard.set_stock(m);
            }),
            "items" => push_line(&wizard.get_items(), self.blank_item_line(), |m| {
                wizard.set_items(m);
            }),
            "assets" => push_line(&wizard.get_assets(), Self::blank_asset_line(), |m| {
                wizard.set_assets(m);
            }),
            _ => {}
        }
    }

    fn remove_opening_line(&self, list: &str, row: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let wizard = app.global::<OpeningWizard>();
        match list {
            "money" => remove_line(&wizard.get_money(), row, |m| wizard.set_money(m)),
            "stock" => remove_line(&wizard.get_stock(), row, |m| wizard.set_stock(m)),
            "items" => remove_line(&wizard.get_items(), row, |m| wizard.set_items(m)),
            "assets" => remove_line(&wizard.get_assets(), row, |m| wizard.set_assets(m)),
            _ => {}
        }
    }

    /// The user typed `text` in `field` of line `row` of `list`.
    fn edit_opening_line(&self, list: &str, row: i32, field: &str, text: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let wizard = app.global::<OpeningWizard>();
        wizard.set_posted(false);
        let text: SharedString = text.into();
        match list {
            "money" => {
                let lines = wizard.get_money();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                match field {
                    "amount" => (line.amount, line.amount_error) = (text, "".into()),
                    "rate" => {
                        (line.rate, line.rate_error) = (text, "".into());
                        (line.rate_suggested, line.rate_typed) = (false, true);
                    }
                    _ => return,
                }
                lines.set_row_data(row, line);
            }
            "stock" => {
                let lines = wizard.get_stock();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                match field {
                    "quantity" => (line.quantity, line.quantity_error) = (text, "".into()),
                    "cost" => (line.cost, line.cost_error) = (text, "".into()),
                    "serials" => (line.serials, line.serials_error) = (text, "".into()),
                    _ => return,
                }
                lines.set_row_data(row, line);
            }
            "items" => {
                let lines = wizard.get_items();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                match field {
                    "amount" => (line.amount, line.amount_error) = (text, "".into()),
                    "rate" => {
                        (line.rate, line.rate_error) = (text, "".into());
                        (line.rate_suggested, line.rate_typed) = (false, true);
                    }
                    "vat" => (line.vat, line.vat_error) = (text, "".into()),
                    "due_date" => (line.due_date, line.due_date_error) = (text, "".into()),
                    _ => return,
                }
                lines.set_row_data(row, line);
            }
            "assets" => {
                let lines = wizard.get_assets();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                match field {
                    "name" => (line.name, line.name_error) = (text, "".into()),
                    "cost" => (line.cost, line.cost_error) = (text, "".into()),
                    "annual_rate" => (line.annual_rate, line.rate_error) = (text, "".into()),
                    "in_service_date" => {
                        (line.in_service_date, line.in_service_error) = (text, "".into());
                    }
                    "accumulated" => {
                        (line.accumulated, line.accumulated_error) = (text, "".into());
                    }
                    _ => return,
                }
                lines.set_row_data(row, line);
            }
            _ => {}
        }
    }

    /// The user picked entry `index` of drop-down `field` of line `row` of `list`.
    fn choose_opening_line(&self, list: &str, row: i32, field: &str, index: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let wizard = app.global::<OpeningWizard>();
        wizard.set_posted(false);
        let base = self.base_currency();
        match (list, field) {
            ("money", "account") => {
                let lines = wizard.get_money();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                let currency = {
                    let inner = self.lock();
                    let data = &inner.opening;
                    id_at(&data.account_ids, index, 1)
                        .and_then(|id| data.accounts.iter().find(|account| account.id == id))
                        .map(|account| account.currency)
                };
                line.account_index = index;
                line.currency = currency.map(|c| c.code()).unwrap_or("").into();
                line.foreign = currency.is_some() && currency != base;
                line.account_error = "".into();
                if line.rate_suggested || line.rate.trim().is_empty() {
                    (line.rate, line.rate_suggested, line.rate_typed) = ("".into(), false, false);
                }
                let foreign = line.foreign.then_some(currency).flatten();
                lines.set_row_data(row, line);
                self.ask_for_opening_rates(&app, foreign.into_iter().collect());
            }
            ("stock", "product") => {
                let lines = wizard.get_stock();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                let tracked = {
                    let inner = self.lock();
                    let data = &inner.opening;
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
                lines.set_row_data(row, line);
            }
            ("items", "kind" | "contact") => {
                let lines = wizard.get_items();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                if field == "kind" {
                    line.kind_index = index;
                } else {
                    line.contact_index = index;
                    line.contact_error = "".into();
                }
                lines.set_row_data(row, line);
            }
            ("items", "currency") => {
                let lines = wizard.get_items();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                let Some(currency) = at(&item_currencies(base), index) else {
                    return;
                };
                line.currency_index = index;
                line.currency = currency.code().into();
                line.foreign = Some(currency) != base;
                line.currency_error = "".into();
                if line.rate_suggested || line.rate.trim().is_empty() {
                    (line.rate, line.rate_suggested, line.rate_typed) = ("".into(), false, false);
                }
                let foreign = line.foreign;
                lines.set_row_data(row, line);
                if foreign {
                    self.ask_for_opening_rates(&app, vec![currency]);
                }
            }
            ("assets", "category") => {
                let lines = wizard.get_assets();
                let Some((row, mut line)) = row_at(&lines, row) else {
                    return;
                };
                line.category_index = index;
                if let Some(category) = at(AssetCategory::ALL, index) {
                    line.annual_rate = suggested_rate(category).into();
                    line.rate_error = "".into();
                }
                lines.set_row_data(row, line);
            }
            _ => {}
        }
    }

    /// The opening date changed: the rates suggested for the old date are emptied and the FIX of
    /// the new one is asked for every foreign currency on the money and open item lines.
    fn opening_date_changed(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        self.lock().opening.rate_epoch += 1;
        let wizard = app.global::<OpeningWizard>();
        let mut currencies = Vec::new();
        let money = wizard.get_money();
        for (row, mut line) in money.iter().enumerate() {
            if line.rate_suggested || line.rate.trim().is_empty() {
                (line.rate, line.rate_suggested, line.rate_typed) = ("".into(), false, false);
                money.set_row_data(row, line.clone());
            }
            if line.foreign {
                currencies.extend(Currency::parse(&line.currency).ok());
            }
        }
        let items = wizard.get_items();
        for (row, mut line) in items.iter().enumerate() {
            if line.rate_suggested || line.rate.trim().is_empty() {
                (line.rate, line.rate_suggested, line.rate_typed) = ("".into(), false, false);
                items.set_row_data(row, line.clone());
            }
            if line.foreign {
                currencies.extend(Currency::parse(&line.currency).ok());
            }
        }
        self.ask_for_opening_rates(&app, currencies);
    }

    /// Asks the FIX of the opening date for each of `currencies` (§7.2): it fills the empty rate
    /// of every money and open item line in that currency, and stays editable. An answer for an
    /// older date, or one that comes back after the user left the screen, is dropped; a rate the
    /// user typed is never replaced, nor filled in again after the user emptied it (until the date
    /// or the line's currency changes).
    fn ask_for_opening_rates(&self, app: &AppWindow, mut currencies: Vec<Currency>) {
        let wizard = app.global::<OpeningWizard>();
        let Ok(date) = NaiveDate::parse_from_str(wizard.get_date().trim(), "%Y-%m-%d") else {
            return;
        };
        let (epoch, shown) = {
            let inner = self.lock();
            (inner.opening.rate_epoch, inner.opening.shown)
        };
        let base = self.base_currency();
        currencies.retain(|currency| Some(*currency) != base);
        currencies.sort_by_key(|currency| currency.code());
        currencies.dedup();
        if !shown {
            return;
        }
        for currency in currencies {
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
                    let current = {
                        let inner = this.lock();
                        inner.opening.shown && inner.opening.rate_epoch == epoch
                    };
                    if !this.is_current(shell) || !current {
                        return;
                    }
                    this.with_window(|app| {
                        let wizard = app.global::<OpeningWizard>();
                        let code = currency.code();
                        let money = wizard.get_money();
                        for (row, mut line) in money.iter().enumerate() {
                            if line.foreign
                                && line.currency == code
                                && line.rate.trim().is_empty()
                                && !line.rate_typed
                            {
                                (line.rate, line.rate_suggested) = (rate.as_str().into(), true);
                                money.set_row_data(row, line);
                            }
                        }
                        let items = wizard.get_items();
                        for (row, mut line) in items.iter().enumerate() {
                            if line.foreign
                                && line.currency == code
                                && line.rate.trim().is_empty()
                                && !line.rate_typed
                            {
                                (line.rate, line.rate_suggested) = (rate.as_str().into(), true);
                                items.set_row_data(row, line);
                            }
                        }
                    });
                },
            );
        }
    }

    /// Shows `errors` on the date, on each line of each step, and which steps have any.
    fn show_opening_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let wizard = app.global::<OpeningWizard>();
        wizard.set_errors(opening_errors(errors));
        let get = |list: &str, row: usize, field: &str| -> SharedString {
            errors
                .get(&list_key(list, row, field))
                .unwrap_or_default()
                .into()
        };
        let money = wizard.get_money();
        for row in 0..money.row_count() {
            if let Some(mut line) = money.row_data(row) {
                line.account_error = get("money", row, "money_account_id");
                line.amount_error = get("money", row, "amount");
                line.rate_error = get("money", row, "rate");
                money.set_row_data(row, line);
            }
        }
        let stock = wizard.get_stock();
        for row in 0..stock.row_count() {
            if let Some(mut line) = stock.row_data(row) {
                line.product_error = get("stock", row, "product_id");
                line.quantity_error = get("stock", row, "quantity");
                line.cost_error = get("stock", row, "cost");
                line.serials_error = get("stock", row, "serials");
                stock.set_row_data(row, line);
            }
        }
        let items = wizard.get_items();
        for row in 0..items.row_count() {
            if let Some(mut line) = items.row_data(row) {
                line.contact_error = get("open_items", row, "contact_id");
                line.currency_error = get("open_items", row, "currency");
                line.amount_error = get("open_items", row, "amount");
                line.rate_error = get("open_items", row, "rate");
                line.vat_error = get("open_items", row, "vat_pending");
                line.due_date_error = get("open_items", row, "due_date");
                items.set_row_data(row, line);
            }
        }
        let assets = wizard.get_assets();
        for row in 0..assets.row_count() {
            if let Some(mut line) = assets.row_data(row) {
                line.name_error = get("assets", row, "name");
                line.cost_error = get("assets", row, "cost");
                line.rate_error = get("assets", row, "annual_rate");
                line.in_service_error = get("assets", row, "in_service_date");
                line.accumulated_error = get("assets", row, "accumulated");
                assets.set_row_data(row, line);
            }
        }
        let has = |list: &str| errors.0.keys().any(|key| key.starts_with(list));
        wizard.set_step_errors(model(vec![
            has("money"),
            has("stock"),
            has("open_items"),
            has("assets"),
        ]));
    }

    /// Records the opening on the wizard (owners only): `busy` guards a second click; once
    /// recorded, the wizard starts over and says so; a refusal shows on the lines it names, and
    /// `opening_exists` explains when an opening can be redone. A refusal reloads the lists, and
    /// one that comes back after the user left the screen is a toast.
    fn post_opening(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(base) = self.base_currency() else {
            return;
        };
        let Some(form) = self.read_opening(&app) else {
            return;
        };
        let (key, accounts, products) = {
            let mut inner = self.lock();
            let data = &mut inner.opening;
            (
                data.key.send(),
                data.accounts.iter().filter_map(copy).collect::<Vec<_>>(),
                data.products.iter().filter_map(copy).collect::<Vec<_>>(),
            )
        };
        let wizard = app.global::<OpeningWizard>();
        self.show_opening_errors(&app, &FormErrors::default());
        wizard.set_posted(false);
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match post_opening(&client, key, &form, base, &accounts, &products).await {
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
                let still_shown = {
                    let data = &this.lock().opening;
                    data.shown && data.key.is(key)
                };
                let on_screen = still_shown
                    && Screen::from_key(&app.get_current_screen()) == Some(Screen::Opening);
                let wizard = app.global::<OpeningWizard>();
                match result {
                    Ok(_) => {
                        if still_shown {
                            this.new_opening(&app);
                            this.render_opening(&app);
                            wizard.set_posted(true);
                            if on_screen {
                                this.load_opening();
                            }
                        }
                    }
                    Err(Err(mut errors)) => {
                        if still_shown {
                            errors = this.lock().opening.key.refused(errors);
                            this.show_opening_errors(&app, &errors);
                            wizard.set_exists(errors.get("form") == Some("opening_exists"));
                        }
                        if on_screen {
                            this.load_opening();
                        } else {
                            let kept = still_shown.then_some(Screen::Opening);
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        if still_shown {
                            let errors = this.lock().opening.key.failed();
                            this.show_opening_errors(&app, &errors);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }
}

/// Adds `line` to the lines of a wizard step, up to the API's limit.
fn push_line<T: Clone + 'static>(lines: &ModelRc<T>, line: T, set: impl FnOnce(ModelRc<T>)) {
    let mut all: Vec<T> = lines.iter().collect();
    if all.len() >= MAX_ENTRIES {
        return;
    }
    all.push(line);
    set(model(all));
}

/// Removes line `row` of a wizard step.
fn remove_line<T: Clone + 'static>(lines: &ModelRc<T>, row: i32, set: impl FnOnce(ModelRc<T>)) {
    let mut all: Vec<T> = lines.iter().collect();
    let Some(row) = usize::try_from(row).ok().filter(|row| *row < all.len()) else {
        return;
    };
    all.remove(row);
    set(model(all));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn opening_defaults_to_the_day_before_the_current_month() {
        assert_eq!(
            default_opening_date(None, day("2026-12-19")),
            Some(day("2026-11-30"))
        );
        assert_eq!(
            default_opening_date(None, day("2026-03-01")),
            Some(day("2026-02-28"))
        );
        assert_eq!(
            default_opening_date(Some(day("2026-10-31")), day("2026-12-19")),
            None
        );
    }

    #[test]
    fn serial_costs_add_up_exactly() {
        assert_eq!(split_cost(300_001, 2), vec![150_001, 150_000]);
        assert_eq!(split_cost(10, 3), vec![4, 3, 3]);
        assert_eq!(split_cost(0, 2), vec![0, 0]);
        assert!(split_cost(5, 0).is_empty());
    }

    #[test]
    fn percents_are_read_in_basis_points() {
        let mut errors = FormErrors::default();
        assert_eq!(percent_field(&mut errors, "a", "30"), Some(3000));
        assert_eq!(percent_field(&mut errors, "b", "12.5 %"), Some(1250));
        assert_eq!(percent_field(&mut errors, "c", "100"), Some(10_000));
        assert_eq!(percent_field(&mut errors, "d", "100.01"), None);
        assert_eq!(percent_field(&mut errors, "e", "-5"), None);
        assert_eq!(percent_field(&mut errors, "f", ""), None);
        assert_eq!(errors.get("d"), Some("rate_range"));
        assert_eq!(errors.get("e"), Some("rate_range"));
        assert_eq!(errors.get("f"), Some("required"));
    }
}
