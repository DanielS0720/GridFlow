//! Every recorded operation (spec §7.7): the list, filtered and read a page at a time; one
//! operation with everything it wrote, its journal entry shown read-only as "Asientos generados";
//! its cancellation; and "Corregir", which cancels it and then opens the form of its kind filled
//! in with its data, so the right one can be recorded.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_api::ops::cancel::CancelRequest;
use gridflow_api::routes::categories::CategoryDto;
use gridflow_api::routes::contacts::ContactDto;
use gridflow_api::routes::fixed_assets::FixedAssetDto;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::open_items::OpenItemsQuery;
use gridflow_api::routes::operations::{OperationDetailDto, OperationsQuery};
use gridflow_api::routes::products::ProductDto;
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{Currency, format_amount};
use gridflow_store::{OpenItemKind, OperationKind, OperationStatus};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem};
use uuid::Uuid;

use super::assets::{AssetForm, DisposalForm};
use super::catalogs::copy;
use super::documents::{
    DocumentForm, DocumentKind, DraftKey, ExpenseForm, OperationRow, PostError, contact_name,
    date_field, id_at, index_of, left_behind, may_be_recorded, model, not_recorded, operation_rows,
    refusal_detail, warning_notes,
};
use super::production_orders::{ProductionForm, with_unit};
use super::settlements::{OwnerMovementForm, SettlementForm, TransferForm};
use super::startup::FormErrors;
use super::{Controller, Screen, UiError, resolve_error};
use crate::help::HelpTopic;
use crate::{
    AppWindow, EntryRow, Messages, MoneyRow, OpeningCost, OperationErrors, OperationLineRow,
    Operations, Orders, PostedWarning,
};

/// How many operations a page of the list holds; "Load more" reads the next page.
pub const PAGE_SIZE: u32 = 100;

/// The statuses the filter offers after "Any status", in order.
const STATUSES: [OperationStatus; 2] = [OperationStatus::Active, OperationStatus::Cancelled];

/// A date filter typed this far is still being typed: it is only checked once it is complete.
const DATE_CHARS: usize = 10;

/// Which operations the list shows. Blank dates and `None` match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OperationsFilter {
    pub kind: Option<OperationKind>,
    /// `YYYY-MM-DD`: only operations dated on or after it.
    pub from: String,
    /// `YYYY-MM-DD`: only operations dated on or before it.
    pub to: String,
    pub status: Option<OperationStatus>,
    pub contact_id: Option<Uuid>,
}

impl OperationsFilter {
    /// The query of the page after `cursor` (the first page for `None`), [`PAGE_SIZE`]
    /// operations long, or the dates to fix (`from`, `to`; `to` before `from` is `date_range`).
    pub fn query(&self, cursor: Option<String>) -> Result<OperationsQuery, FormErrors> {
        let mut errors = FormErrors::default();
        let from = date_field(&mut errors, "from", &self.from, false);
        let to = date_field(&mut errors, "to", &self.to, false);
        if let (Some(from), Some(to)) = (from, to)
            && to < from
        {
            errors.add("to", "date_range");
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(OperationsQuery {
            kind: self.kind,
            from,
            to,
            status: self.status,
            contact_id: self.contact_id,
            limit: Some(PAGE_SIZE),
            cursor,
        })
    }
}

/// One page of the list, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationsPage {
    pub rows: Vec<OperationRow>,
    /// Where "Load more" continues; `None` on the last page.
    pub next_cursor: Option<String>,
}

async fn page_of(
    client: &ApiClient,
    query: &OperationsQuery,
    contacts: &[ContactDto],
) -> Result<OperationsPage, ClientError> {
    let page = client.operations(query).await?;
    Ok(OperationsPage {
        rows: operation_rows(&page.operations, contacts),
        next_cursor: page.next_cursor,
    })
}

/// The page of the operations `filter` matches after `cursor` (the first page for `None`),
/// with the names of their contacts. A filter with a wrong date sends nothing.
pub async fn load_page(
    client: &ApiClient,
    filter: &OperationsFilter,
    cursor: Option<String>,
) -> Result<OperationsPage, PostError> {
    let query = filter.query(cursor).map_err(PostError::Invalid)?;
    let contacts = client.contacts().await.map_err(PostError::Failed)?.contacts;
    page_of(client, &query, &contacts)
        .await
        .map_err(PostError::Failed)
}

/// An operation and what the screen needs besides it to show it, cancel it and correct it.
#[derive(Debug)]
pub struct LoadedOperation {
    pub detail: OperationDetailDto,
    /// The last day of the last closed period, read with the operation.
    pub closed_through: Option<NaiveDate>,
    /// The currency of each open item the operation settled.
    pub item_currencies: HashMap<Uuid, Currency>,
    /// The due date of the receivable or payable the operation left, if any.
    pub due_date: Option<NaiveDate>,
    /// The fixed asset an asset purchase bought.
    pub asset: Option<FixedAssetDto>,
    /// The products of its lines, as they are now.
    pub products: Vec<ProductDto>,
    /// Of the active opening: other operations are active, so once cancelled it could not be
    /// loaded again.
    pub other_operations: bool,
}

impl LoadedOperation {
    /// A line sells or buys a product tracked by serial number: a correction asks for its
    /// serial numbers again, as the recorded detail does not carry them.
    fn serial_tracked(&self) -> bool {
        self.products.iter().any(|product| product.serial_tracked)
    }
}

/// The receivables or payables an operation of `kind` leaves owing or settles.
fn item_kind(kind: OperationKind) -> Option<OpenItemKind> {
    match kind {
        OperationKind::Sale
        | OperationKind::Collection
        | OperationKind::CustomerReturn
        | OperationKind::SaleDiscount => Some(OpenItemKind::Receivable),
        OperationKind::Purchase
        | OperationKind::Expense
        | OperationKind::AssetPurchase
        | OperationKind::Payment
        | OperationKind::SupplierReturn
        | OperationKind::PurchaseDiscount => Some(OpenItemKind::Payable),
        _ => None,
    }
}

/// Whether any operation other than an opening or a cancellation is active, which is when the API
/// refuses an opening.
async fn other_operations(client: &ApiClient) -> Result<bool, ClientError> {
    let mut cursor = None;
    loop {
        let query = OperationsQuery {
            kind: None,
            from: None,
            to: None,
            status: Some(OperationStatus::Active),
            contact_id: None,
            limit: Some(PAGE_SIZE),
            cursor,
        };
        let page = client.operations(&query).await?;
        let other = |kind| !matches!(kind, OperationKind::Opening | OperationKind::Cancellation);
        if page.operations.iter().any(|item| other(item.kind)) {
            return Ok(true);
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(false);
        }
    }
}

/// Reads operation `id` with the closed periods, the currencies of the items it settled, the due
/// date of the item it left owing and the asset it bought.
pub async fn load_operation(client: &ApiClient, id: Uuid) -> Result<LoadedOperation, ClientError> {
    let (response, settings) = tokio::try_join!(client.operation(id), client.settings())?;
    let detail = response.operation;
    let settled: HashSet<Uuid> = detail
        .settlements
        .iter()
        .map(|settlement| settlement.open_item_id)
        .collect();
    let mut item_currencies = HashMap::new();
    let mut due_date = None;
    if let Some(kind) = item_kind(detail.header.kind) {
        let query = OpenItemsQuery { kind, open: false };
        for item in client.open_items(&query).await?.open_items {
            if item.operation_id == detail.header.id && due_date.is_none() {
                due_date = item.due_date;
            }
            if settled.contains(&item.id)
                && let Ok(currency) = Currency::parse(&item.currency)
            {
                item_currencies.insert(item.id, currency);
            }
        }
    }
    let asset = if detail.header.kind == OperationKind::AssetPurchase {
        client
            .fixed_assets()
            .await?
            .fixed_assets
            .into_iter()
            .find(|asset| asset.operation_id == detail.header.id)
    } else {
        None
    };
    let used: HashSet<Uuid> = detail
        .lines
        .iter()
        .filter_map(|line| line.product_id)
        .collect();
    let mut products = Vec::new();
    if !used.is_empty() {
        products = client.products().await?.products;
        products.retain(|product| used.contains(&product.id));
    }
    let active_opening = detail.header.kind == OperationKind::Opening
        && detail.header.status == OperationStatus::Active;
    let other_operations = active_opening && other_operations(client).await?;
    Ok(LoadedOperation {
        detail,
        closed_through: settings.closed_through,
        item_currencies,
        due_date,
        asset,
        products,
        other_operations,
    })
}

/// A line of an operation, formatted in its currency. A line of a production order has a role and
/// a cost instead of a price, a subtotal, VAT and a total.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineView {
    /// Of a production order: `output` or `input`; empty for any other operation.
    pub role_key: &'static str,
    pub description: String,
    /// Of a production order, with the product's unit.
    pub quantity: String,
    pub unit_price: String,
    pub subtotal: String,
    pub tax: String,
    pub total: String,
    /// Of a production order, in the base currency: what the goods made are worth, or what the
    /// ingredient used cost.
    pub cost: String,
}

/// What a settlement applied to an open item, in the item's currency, and the base value paid.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettlementView {
    pub amount: String,
    pub paid_base: String,
}

/// Money that entered (positive) or left (negative) a money account, in its currency.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MovementView {
    pub account: String,
    pub amount: String,
}

/// A line of the journal entry, in the base currency; a blank side is zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryLineView {
    /// `Messages.account-text` key: a system account, or `money` for a money account.
    pub account_key: String,
    /// The money account's name, or the category's.
    pub name: String,
    pub debit: String,
    pub credit: String,
}

/// An operation ready for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationDetailView {
    pub id: Uuid,
    pub kind: OperationKind,
    pub date: NaiveDate,
    pub status: OperationStatus,
    pub contact: String,
    pub currency: String,
    pub rate: Option<String>,
    pub memo: String,
    pub related_id: Option<Uuid>,
    pub cancels_id: Option<Uuid>,
    pub lines: Vec<LineView>,
    pub settlements: Vec<SettlementView>,
    pub movements: Vec<MovementView>,
    /// "Asientos generados": the entry it posted, read-only.
    pub entry_date: NaiveDate,
    pub entry: Vec<EntryLineView>,
    pub entry_debits: String,
    pub entry_credits: String,
    /// Why it cannot be cancelled (`already_cancelled`, `not_cancellable`); `None` when it can
    /// be tried (the API may still refuse, such as for `has_dependents`).
    pub blocked: Option<&'static str>,
    /// "Corregir" can open a form of its kind filled in with it.
    pub correctable: bool,
    /// It is the active opening and it loaded goods: an owner can correct what they cost.
    pub corrects_cost: bool,
    /// See [`LoadedOperation::other_operations`].
    pub other_operations: bool,
    /// A line is of a product tracked by serial number: a correction asks for them again.
    pub serial_tracked: bool,
    /// Its date is in a closed period: the cancellation goes on `cancel_date` instead.
    pub period_closed: bool,
    pub closed_through: Option<NaiveDate>,
    /// `YYYY-MM-DD`: the operation's own date while it is open; otherwise today, or the first
    /// open day when today is still closed.
    pub cancel_date: String,
}

/// Whether the cancellation of an operation dated `date` lands in a closed period, and the date
/// it is recorded on (§7.7): its own date while open; otherwise `today`, or the first day after
/// `closed_through` if today is not after it.
pub fn cancel_date(
    date: NaiveDate,
    closed_through: Option<NaiveDate>,
    today: NaiveDate,
) -> (bool, NaiveDate) {
    match closed_through {
        Some(closed) if date <= closed => {
            let first_open = closed.succ_opt().unwrap_or(closed);
            (true, today.max(first_open))
        }
        _ => (false, date),
    }
}

/// Why an operation cannot be cancelled, as the API would answer: a cancelled one is
/// `already_cancelled`; a cancellation or a depreciation is `not_cancellable`.
pub fn blocked(kind: OperationKind, status: OperationStatus) -> Option<&'static str> {
    if status == OperationStatus::Cancelled {
        Some("already_cancelled")
    } else if matches!(
        kind,
        OperationKind::Cancellation | OperationKind::Depreciation
    ) {
        Some("not_cancellable")
    } else {
        None
    }
}

fn money(amount: i64, currency: Currency) -> String {
    format!("{} {}", format_amount(amount, currency), currency.code())
}

fn side(amount: i64, base: Currency) -> String {
    if amount == 0 {
        String::new()
    } else {
        format_amount(amount, base)
    }
}

fn sum(mut amounts: impl Iterator<Item = i64>, base: Currency) -> String {
    amounts
        .try_fold(0_i64, i64::checked_add)
        .map(|total| format_amount(total, base))
        .unwrap_or_else(|| "—".to_owned())
}

impl OperationDetailView {
    /// The view of `loaded`, with the names of its contact, accounts and categories, amounts in
    /// their currencies (`base` for the base values and the entry), and the date a cancellation
    /// would take on `today`.
    pub fn new(
        loaded: &LoadedOperation,
        contacts: &[ContactDto],
        accounts: &[MoneyAccountDto],
        categories: &[CategoryDto],
        base: Currency,
        today: NaiveDate,
    ) -> OperationDetailView {
        let detail = &loaded.detail;
        let header = &detail.header;
        let currency = Currency::parse(&header.currency).ok();
        let amount = |minor: i64| {
            currency
                .map(|currency| format_amount(minor, currency))
                .unwrap_or_default()
        };
        let account = |id: Uuid| accounts.iter().find(|account| account.id == id);
        let lines = detail
            .lines
            .iter()
            .map(|line| match line.production_role {
                Some(role) => LineView {
                    role_key: role.key(),
                    description: line.description.clone(),
                    quantity: line
                        .quantity
                        .map(|quantity| with_unit(quantity, line.product_id, &loaded.products))
                        .unwrap_or_default(),
                    cost: format_amount(line.cost_base, base),
                    ..LineView::default()
                },
                None => LineView {
                    description: line.description.clone(),
                    quantity: line.quantity.map(|q| q.to_string()).unwrap_or_default(),
                    unit_price: line.unit_price.map(amount).unwrap_or_default(),
                    subtotal: amount(line.subtotal),
                    tax: amount(line.tax),
                    total: amount(line.total),
                    ..LineView::default()
                },
            })
            .collect();
        let settlements = detail
            .settlements
            .iter()
            .map(|settlement| SettlementView {
                amount: loaded
                    .item_currencies
                    .get(&settlement.open_item_id)
                    .map(|currency| money(settlement.amount, *currency))
                    .unwrap_or_default(),
                paid_base: money(settlement.paid_base, base),
            })
            .collect();
        let movements = detail
            .movements
            .iter()
            .map(|movement| match account(movement.money_account_id) {
                Some(account) => MovementView {
                    account: account.name.clone(),
                    amount: money(movement.amount, account.currency),
                },
                None => MovementView {
                    account: String::new(),
                    amount: money(movement.amount_base, base),
                },
            })
            .collect();
        let entry = detail
            .entry
            .lines
            .iter()
            .map(|line| {
                let name = match line.money_account_id {
                    Some(id) => account(id).map(|account| account.name.clone()),
                    None => line.category_id.and_then(|id| {
                        categories
                            .iter()
                            .find(|category| category.id == id)
                            .map(|category| category.name.clone())
                    }),
                };
                EntryLineView {
                    account_key: line.account.clone(),
                    name: name.unwrap_or_default(),
                    debit: side(line.debit, base),
                    credit: side(line.credit, base),
                }
            })
            .collect();
        let (period_closed, cancel_on) = cancel_date(header.date, loaded.closed_through, today);
        let blocked = blocked(header.kind, header.status);
        OperationDetailView {
            id: header.id,
            kind: header.kind,
            date: header.date,
            status: header.status,
            contact: contact_name(contacts, header.contact_id),
            currency: header.currency.clone(),
            rate: header.rate.clone(),
            memo: header.memo.clone(),
            related_id: header.related_id,
            cancels_id: header.cancels_id,
            lines,
            settlements,
            movements,
            entry_date: detail.entry.date,
            entry,
            entry_debits: sum(detail.entry.lines.iter().map(|line| line.debit), base),
            entry_credits: sum(detail.entry.lines.iter().map(|line| line.credit), base),
            blocked,
            correctable: blocked.is_none() && CorrectionDraft::of(loaded, accounts, "").is_some(),
            corrects_cost: header.kind == OperationKind::Opening
                && blocked.is_none()
                && detail.lines.iter().any(|line| line.product_id.is_some()),
            other_operations: loaded.other_operations,
            serial_tracked: loaded.serial_tracked(),
            period_closed,
            closed_through: loaded.closed_through,
            cancel_date: cancel_on.to_string(),
        }
    }
}

/// The form a correction opens, filled in with the cancelled operation.
#[derive(Debug, Clone)]
pub enum CorrectionDraft {
    /// A sale or a purchase.
    Document(DocumentForm),
    Expense(ExpenseForm),
    /// An asset purchase.
    Asset(AssetForm),
    /// A collection or a payment.
    Settlement(SettlementForm),
    Transfer(TransferForm),
    /// An owner contribution or withdrawal.
    Owner(OwnerMovementForm),
    /// An asset disposal.
    Disposal(DisposalForm),
    /// A production order.
    Production(ProductionForm),
}

impl CorrectionDraft {
    /// The form of `loaded`, dated `date`, read with `accounts` (the currencies of its money);
    /// `None` when its kind has no form here: an opening, an inventory adjustment (the recorded
    /// lines do not say whether they were shrinkage or a count), a return or a discount (their
    /// forms read what is still returnable from the source document), a depreciation or a
    /// cancellation.
    pub fn of(
        loaded: &LoadedOperation,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<CorrectionDraft> {
        let detail = &loaded.detail;
        match detail.header.kind {
            OperationKind::Sale | OperationKind::Purchase => {
                DocumentForm::from_operation(detail, loaded.due_date, accounts, date)
                    .map(CorrectionDraft::Document)
            }
            OperationKind::Expense => {
                ExpenseForm::from_operation(detail, loaded.due_date, accounts, date)
                    .map(CorrectionDraft::Expense)
            }
            OperationKind::AssetPurchase => AssetForm::from_operation(
                detail,
                loaded.asset.as_ref()?,
                loaded.due_date,
                accounts,
                date,
            )
            .map(CorrectionDraft::Asset),
            OperationKind::Collection | OperationKind::Payment => {
                SettlementForm::from_operation(detail, &loaded.item_currencies, accounts, date)
                    .map(CorrectionDraft::Settlement)
            }
            OperationKind::Transfer => {
                TransferForm::from_operation(detail, accounts, date).map(CorrectionDraft::Transfer)
            }
            OperationKind::OwnerContribution | OperationKind::OwnerWithdrawal => {
                OwnerMovementForm::from_operation(detail, accounts, date)
                    .map(CorrectionDraft::Owner)
            }
            OperationKind::AssetDisposal => {
                DisposalForm::from_operation(detail, date).map(CorrectionDraft::Disposal)
            }
            OperationKind::Production => {
                let mut form = ProductionForm::from_detail(detail, &loaded.products)?;
                form.date = date.to_owned();
                Some(CorrectionDraft::Production(form))
            }
            _ => None,
        }
    }

    /// Dates the form `date`.
    pub fn set_date(&mut self, date: &str) {
        match self {
            CorrectionDraft::Document(form) => form.date = date.to_owned(),
            CorrectionDraft::Expense(form) => form.date = date.to_owned(),
            CorrectionDraft::Asset(form) => form.set_date(date),
            CorrectionDraft::Settlement(form) => form.date = date.to_owned(),
            CorrectionDraft::Transfer(form) => form.date = date.to_owned(),
            CorrectionDraft::Owner(form) => form.date = date.to_owned(),
            CorrectionDraft::Disposal(form) => form.date = date.to_owned(),
            CorrectionDraft::Production(form) => form.date = date.to_owned(),
        }
    }

    /// The screen whose form records it.
    pub fn screen(&self) -> Screen {
        match self {
            CorrectionDraft::Document(form) => form.kind.screen(),
            CorrectionDraft::Expense(_) => Screen::Expenses,
            CorrectionDraft::Asset(_) | CorrectionDraft::Disposal(_) => Screen::FixedAssets,
            CorrectionDraft::Settlement(_)
            | CorrectionDraft::Transfer(_)
            | CorrectionDraft::Owner(_) => Screen::Settlements,
            CorrectionDraft::Production(_) => Screen::Production,
        }
    }

    /// The document kind of a sale, purchase or expense form.
    pub fn document_kind(&self) -> Option<DocumentKind> {
        match self {
            CorrectionDraft::Document(form) => Some(form.kind),
            CorrectionDraft::Expense(_) => Some(DocumentKind::Expense),
            _ => None,
        }
    }
}

/// An operation cancelled, and the form to record it again.
#[derive(Debug)]
pub struct Correction {
    pub cancellation: PostedOperationResponse,
    /// Dated as the cancellation: the operation's own date while its period is open.
    pub draft: CorrectionDraft,
}

/// A refusal of the cancellation of an operation of `kind`, on the form: the code under `form`
/// (with the API's message under `form_detail` and the help that explains it under `form_help`),
/// and a closed period or a date before the opening also on the date.
fn cancel_refusal(kind: OperationKind, error: ClientError) -> PostError {
    let ClientError::Api {
        status: 409 | 422,
        code,
        message,
        ..
    } = &error
    else {
        return PostError::Failed(error);
    };
    let mut errors = FormErrors::default();
    let (shown, help) = match code.as_str() {
        "period_closed" => {
            errors.add("date", "period_closed");
            ("period_closed", Some(HelpTopic::PeriodClose))
        }
        "layer_consumed" if kind == OperationKind::Production => (
            "cancel_production_consumed",
            Some(HelpTopic::CancelAndCorrect),
        ),
        "layer_consumed" if kind == OperationKind::Opening => {
            ("cancel_opening_consumed", Some(HelpTopic::OpeningCost))
        }
        "layer_consumed" if kind == OperationKind::CostCorrection => {
            ("cancel_cost_changed", Some(HelpTopic::OpeningCost))
        }
        "has_dependents" if kind == OperationKind::Opening => {
            ("opening_has_dependents", Some(HelpTopic::OpeningCost))
        }
        "layer_consumed" => (
            "cancel_layer_consumed",
            Some(HelpTopic::InventoryAdjustment),
        ),
        "already_cancelled"
        | "not_cancellable"
        | "has_dependents"
        | "insufficient_stock_at_date"
        | "serial_unavailable_at_date" => (code.as_str(), Some(HelpTopic::CancelAndCorrect)),
        "validation_error" if message.contains("opening balance") => {
            errors.add("date", "before_opening");
            ("validation_error", Some(HelpTopic::Opening))
        }
        other => (other, None),
    };
    errors.add("form", shown);
    errors.add("form_detail", &refusal_detail(code, message));
    if let Some(topic) = help {
        errors.add("form_help", topic.key());
    }
    PostError::Invalid(errors)
}

/// Cancels operation `id`, of `kind` (§7.7). `date` is only used when the operation's own date is
/// in a closed period: the cancellation is then recorded on it.
pub async fn cancel(
    client: &ApiClient,
    key: DraftKey,
    id: Uuid,
    kind: OperationKind,
    date: &str,
) -> Result<PostedOperationResponse, PostError> {
    let mut errors = FormErrors::default();
    let Some(date) = date_field(&mut errors, "date", date, true) else {
        return Err(PostError::Invalid(errors));
    };
    client
        .cancel_operation(id, key.uuid(), &CancelRequest { date, memo: None })
        .await
        .map_err(|error| cancel_refusal(kind, error))
}

/// "Corregir" (§7.7): cancels `loaded` on `date` (see [`cancel`]), then gives its form filled
/// in, dated as the cancellation. A kind with no form is not cancelled (`not_correctable`), and
/// when the cancellation is refused no form is given.
pub async fn correct(
    client: &ApiClient,
    key: DraftKey,
    loaded: &LoadedOperation,
    date: &str,
    accounts: &[MoneyAccountDto],
) -> Result<Correction, PostError> {
    let Some(mut draft) = CorrectionDraft::of(loaded, accounts, date) else {
        let mut errors = FormErrors::default();
        errors.add("form", "not_correctable");
        errors.add("form_help", HelpTopic::CancelAndCorrect.key());
        return Err(PostError::Invalid(errors));
    };
    let header = &loaded.detail.header;
    let cancellation = cancel(client, key, header.id, header.kind, date).await?;
    draft.set_date(&cancellation.operation.header.date.to_string());
    Ok(Correction {
        cancellation,
        draft,
    })
}

/// What the confirmation on screen is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Cancel,
    Correct,
}

impl Action {
    fn of(key: &str) -> Option<Action> {
        match key {
            "cancel" => Some(Action::Cancel),
            "correct" => Some(Action::Correct),
            _ => None,
        }
    }
}

/// What a confirmed action did.
enum Done {
    Cancelled(Box<PostedOperationResponse>),
    Corrected(Box<Correction>),
    /// The server did not say whether it cancelled the operation.
    Unanswered,
}

/// A cancellation that may be recorded. A retry sends the same date with the same key, so it gives
/// back the cancellation if there is one.
#[derive(Debug, Clone)]
struct Unanswered {
    key: DraftKey,
    date: String,
    /// The operation as it was before. Read again it may already be cancelled, and then the
    /// retry, which is what opens the corrected form, could not be asked for.
    loaded: Arc<LoadedOperation>,
}

/// What the operations screen loaded.
#[derive(Debug, Default)]
pub(super) struct OperationsData {
    /// The screen was opened since the last sign-in.
    shown: bool,
    /// The filter of the rows on screen.
    filter: OperationsFilter,
    contacts: Vec<ContactDto>,
    accounts: Vec<MoneyAccountDto>,
    categories: Vec<CategoryDto>,
    rows: Vec<OperationRow>,
    next_cursor: Option<String>,
    /// The ids behind the contact filter after its first entry ("Any contact").
    contact_ids: Vec<Uuid>,
    /// The operation whose detail is shown, by id.
    selected: Option<Uuid>,
    loaded: Option<Arc<LoadedOperation>>,
    /// The cancellations the server did not answer, by the operation they cancel, until a retry
    /// gets an answer. Signing out drops them.
    unanswered: HashMap<Uuid, Unanswered>,
    /// The cancellation being sent, by the operation it cancels.
    sending: Option<(Uuid, Unanswered)>,
    view: Option<OperationDetailView>,
    /// Counts first pages: a page of an older filter or reload is dropped.
    list_generation: u64,
    /// Counts detail loads: an older one is dropped.
    detail_generation: u64,
    /// Corrected forms (§7.7) waiting for their screen, oldest first: each is put on its form
    /// the next time its screen opens, so a cancelled operation never loses its data. Signing
    /// out drops them.
    staged: Vec<Staged>,
    /// The form that holds a corrected form put there and not recorded yet, and its screen.
    /// While one is there (or one is staged), no other operation can be corrected: the next
    /// corrected form would replace it.
    on_form: Option<(CorrectionForm, Screen)>,
}

impl OperationsData {
    /// Whether nobody knows if a cancellation was recorded.
    pub(super) fn in_doubt(&self) -> bool {
        !self.unanswered.is_empty()
    }

    /// The screens of the corrected forms that wait for them, oldest first.
    pub(super) fn staged_screens(&self) -> Vec<Screen> {
        let screens = self.staged.iter().map(|staged| staged.draft.screen());
        screens.collect()
    }

    /// The operation shown, as it was read.
    pub(super) fn shown_operation(&self) -> Option<Arc<LoadedOperation>> {
        self.loaded.clone()
    }

    /// The operation shown, ready for the screen, unless its cancellation was not answered.
    pub(super) fn shown_view(&self) -> Option<&OperationDetailView> {
        self.view
            .as_ref()
            .filter(|view| !self.unanswered.contains_key(&view.id))
    }
}

/// A form that can hold a corrected operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CorrectionForm {
    /// The sale, purchase and expense form.
    Documents,
    /// The asset purchase form.
    Asset,
    /// The asset disposal form.
    Disposal,
    /// The collections, payments and money movements form.
    Settlements,
    /// The production order form.
    Production,
}

/// A corrected form waiting for its screen.
#[derive(Debug)]
struct Staged {
    draft: CorrectionDraft,
    /// It was staged while its screen was on view: it waits until the user opens a screen, so
    /// it never replaces what is being typed there.
    waiting: bool,
}

fn operation_errors(errors: &FormErrors) -> OperationErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    OperationErrors {
        from: get("from"),
        to: get("to"),
        date: get("date"),
        form: get("form"),
        form_detail: get("form_detail"),
        form_help: get("form_help"),
    }
}

fn today_date() -> NaiveDate {
    chrono::Local::now().date_naive()
}

impl Controller {
    pub(super) fn wire_operations(&self, app: &AppWindow) {
        let operations = app.global::<Operations>();
        let this = self.clone();
        operations.on_filter_edited(move |field| this.operations_filter_edited(&field));
        let this = self.clone();
        operations.on_load_more(move || this.load_more_operations());
        let this = self.clone();
        operations.on_select_row(move |row| this.select_operation(row));
        let this = self.clone();
        operations.on_ask(move |action| this.ask_operation_action(&action));
        let this = self.clone();
        operations.on_keep(move || {
            this.with_window(|app| app.global::<Operations>().set_confirming("".into()));
            let unanswered = {
                let inner = this.lock();
                let data = &inner.operations;
                data.selected.filter(|id| data.unanswered.contains_key(id))
            };
            if let Some(id) = unanswered {
                this.load_operation_detail(id);
            }
        });
        let this = self.clone();
        operations.on_confirm(move || this.confirm_operation_action());
        let this = self.clone();
        operations.on_open_pending(move || this.open_pending_correction());
    }

    /// The shell opened the screen `key`: the operations screen reads the first page of its
    /// filter again (other screens may have recorded operations) and the operation shown.
    pub(super) fn open_operations(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Operations) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().operations.shown, true);
        if first {
            self.with_window(|app| self.render_operations(app));
        }
        self.with_window(|app| {
            let pending = self.pending_correction().filter(|_| app.get_can_write());
            app.global::<Operations>()
                .set_pending_correction(pending.map(Screen::key).unwrap_or_default().into());
        });
        self.load_operations(true);
    }

    /// Another screen opened: pages and details still loading are dropped.
    pub(super) fn leave_operations(&self) {
        let mut inner = self.lock();
        inner.operations.list_generation += 1;
        inner.operations.detail_generation += 1;
        drop(inner);
        self.with_window(|app| app.global::<Operations>().set_confirming("".into()));
    }

    /// The session ended by itself: the corrected forms and the cancellations that may be recorded
    /// stay. No answer will come for the one being sent.
    pub(super) fn suspend_operations(&self) {
        self.leave_operations();
        let data = &mut self.lock().operations;
        if let Some((id, sent)) = data.sending.take() {
            data.unanswered.insert(id, sent);
        }
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_operations(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.operations;
            *data = OperationsData {
                staged: Vec::new(),
                list_generation: data.list_generation + 1,
                detail_generation: data.detail_generation + 1,
                ..OperationsData::default()
            };
        }
        let operations = app.global::<Operations>();
        operations.set_kind_names(ModelRc::default());
        operations.set_kind_index(0);
        operations.set_status_names(ModelRc::default());
        operations.set_status_index(0);
        operations.set_contact_names(ModelRc::default());
        operations.set_contact_index(0);
        operations.set_from("".into());
        operations.set_to("".into());
        operations.set_rows(ModelRc::default());
        operations.set_has_more(false);
        operations.set_confirming("".into());
        operations.set_result("".into());
        operations.set_pending_correction("".into());
        operations.set_errors(OperationErrors::default());
        operations.set_has_detail(false);
    }

    /// Reads the first page of the filter on screen with the catalogs that name its rows. A new
    /// filter (`reset`) also drops the operation shown; a reload after a cancellation keeps it
    /// and reads it again.
    pub(super) fn load_operations(&self, keep_selection: bool) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (generation, filter) = {
            let mut inner = self.lock();
            let data = &mut inner.operations;
            data.list_generation += 1;
            if !keep_selection {
                data.selected = None;
                data.loaded = None;
                data.view = None;
                data.detail_generation += 1;
            }
            (data.list_generation, data.filter.clone())
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let query = filter.query(None).map_err(Err)?;
                let loaded = async {
                    let (contacts, accounts, categories) = tokio::try_join!(
                        client.contacts(),
                        client.money_accounts(),
                        client.categories(),
                    )?;
                    let page = page_of(&client, &query, &contacts.contacts).await?;
                    Ok((
                        contacts.contacts,
                        accounts.money_accounts,
                        categories.categories,
                        page,
                    ))
                };
                loaded.await.map_err(|error: ClientError| {
                    Ok(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))
                })
            },
            move |result: Result<_, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) || this.lock().operations.list_generation != generation {
                    return;
                }
                match result {
                    Ok((contacts, accounts, categories, page)) => {
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.operations;
                            data.contacts = contacts;
                            data.accounts = accounts;
                            data.categories = categories;
                            data.rows = page.rows;
                            data.next_cursor = page.next_cursor;
                        }
                        this.with_window(|app| {
                            let operations = app.global::<Operations>();
                            operations.set_selection_epoch(
                                operations.get_selection_epoch().wrapping_add(1),
                            );
                            this.render_operations(app);
                        });
                        let selected = this.lock().operations.selected;
                        if let Some(id) = selected {
                            this.load_operation_detail(id);
                        }
                    }
                    Err(Err(errors)) => this.with_window(|app| {
                        let operations = app.global::<Operations>();
                        let mut shown = operations.get_errors();
                        let found = operation_errors(&errors);
                        shown.from = found.from;
                        shown.to = found.to;
                        operations.set_errors(shown);
                    }),
                    Err(Ok(error)) => this.fail(error),
                }
            },
        );
    }

    /// "Load more": reads the page after the last one on screen and adds it below. A page that
    /// comes back after the filter changed, the list reloaded or another page was added is
    /// dropped.
    fn load_more_operations(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (generation, filter, cursor, contacts) = {
            let inner = self.lock();
            let data = &inner.operations;
            let Some(cursor) = data.next_cursor.clone() else {
                return;
            };
            (
                data.list_generation,
                data.filter.clone(),
                cursor,
                data.contacts.iter().filter_map(copy).collect::<Vec<_>>(),
            )
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        let requested = cursor.clone();
        self.bridge.spawn_ui(
            async move {
                let Ok(query) = filter.query(Some(cursor)) else {
                    return Ok(None);
                };
                page_of(&client, &query, &contacts)
                    .await
                    .map(Some)
                    .map_err(|error| {
                        resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                    })
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                match result {
                    Ok(Some(page)) => {
                        let current = {
                            let mut inner = this.lock();
                            let data = &mut inner.operations;
                            let current = data.list_generation == generation
                                && data.next_cursor.as_deref() == Some(requested.as_str());
                            if current {
                                data.rows.extend(page.rows);
                                data.next_cursor = page.next_cursor;
                            }
                            current
                        };
                        if current {
                            this.with_window(|app| this.render_operations(app));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// A filter changed: a complete, valid filter that differs from the one on screen reads its
    /// first page again; a date still being typed waits, and a wrong one shows its error.
    fn operations_filter_edited(&self, field: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let operations = app.global::<Operations>();
        let from: String = operations.get_from().trim().to_owned();
        let to: String = operations.get_to().trim().to_owned();
        let filter = {
            let inner = self.lock();
            let data = &inner.operations;
            OperationsFilter {
                kind: usize::try_from(operations.get_kind_index())
                    .ok()
                    .and_then(|index| index.checked_sub(1))
                    .and_then(|index| OperationKind::ALL.get(index).copied()),
                from: from.clone(),
                to: to.clone(),
                status: usize::try_from(operations.get_status_index())
                    .ok()
                    .and_then(|index| index.checked_sub(1))
                    .and_then(|index| STATUSES.get(index).copied()),
                contact_id: id_at(&data.contact_ids, operations.get_contact_index(), 1),
            }
        };
        let typing = |text: &str| {
            !text.is_empty()
                && text.chars().count() < DATE_CHARS
                && NaiveDate::parse_from_str(text, "%Y-%m-%d").is_err()
        };
        if (field == "from" && typing(&from)) || (field == "to" && typing(&to)) {
            return;
        }
        let mut shown = operations.get_errors();
        match filter.query(None) {
            Err(errors) => {
                let found = operation_errors(&errors);
                shown.from = found.from;
                shown.to = found.to;
                operations.set_errors(shown);
            }
            Ok(_) => {
                shown.from = "".into();
                shown.to = "".into();
                operations.set_errors(shown);
                let changed = {
                    let mut inner = self.lock();
                    let data = &mut inner.operations;
                    let changed = data.filter != filter;
                    if changed {
                        data.filter = filter;
                        data.rows.clear();
                        data.next_cursor = None;
                    }
                    changed
                };
                if changed {
                    operations.set_confirming("".into());
                    operations.set_result("".into());
                    self.render_operations(&app);
                    self.load_operations(false);
                }
            }
        }
    }

    /// The user highlighted row `row`: its operation is read and shown. A highlight dropped by
    /// a reload (`-1`) keeps the operation shown.
    fn select_operation(&self, row: i32) {
        let id = {
            let mut inner = self.lock();
            let data = &mut inner.operations;
            let Some(id) = usize::try_from(row)
                .ok()
                .and_then(|row| data.rows.get(row))
                .map(|row| row.id)
            else {
                return;
            };
            if data.selected == Some(id) {
                return;
            }
            data.selected = Some(id);
            data.loaded = None;
            data.view = None;
            id
        };
        self.with_window(|app| {
            let operations = app.global::<Operations>();
            operations.set_confirming("".into());
            operations.set_result("".into());
            app.global::<OpeningCost>().set_recorded("".into());
            let mut errors = operations.get_errors();
            errors.date = "".into();
            errors.form = "".into();
            errors.form_detail = "".into();
            errors.form_help = "".into();
            operations.set_errors(errors);
            self.render_operation_detail(app);
        });
        self.load_operation_detail(id);
    }

    /// Reads operation `id` and shows it, unless another one was chosen or the screen was left
    /// meanwhile. One whose cancellation was not answered is shown as it was, without reading it.
    fn load_operation_detail(&self, id: Uuid) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.operations.detail_generation += 1;
            inner.operations.detail_generation
        };
        let unanswered = self.lock().operations.unanswered.get(&id).cloned();
        if let Some(unanswered) = unanswered {
            self.show_operation(unanswered.loaded);
            self.with_window(|app| {
                let operations = app.global::<Operations>();
                let mut errors = operations.get_errors();
                errors.form = "cancel_unconfirmed".into();
                errors.form_detail = "".into();
                errors.form_help = "".into();
                operations.set_errors(errors);
            });
            return;
        }
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                load_operation(&client, id).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                let current = {
                    let inner = this.lock();
                    inner.operations.detail_generation == generation
                        && inner.operations.selected == Some(id)
                };
                if !current {
                    return;
                }
                match result {
                    Ok(loaded) => this.show_operation(Arc::new(loaded)),
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Shows `loaded`, the operation chosen in the list.
    fn show_operation(&self, loaded: Arc<LoadedOperation>) {
        let base = self.base_currency();
        let date = {
            let mut inner = self.lock();
            let data = &mut inner.operations;
            data.view = base.map(|base| {
                OperationDetailView::new(
                    &loaded,
                    &data.contacts,
                    &data.accounts,
                    &data.categories,
                    base,
                    today_date(),
                )
            });
            data.loaded = Some(loaded.clone());
            data.view
                .as_ref()
                .map(|view| view.cancel_date.clone())
                .unwrap_or_default()
        };
        self.with_window(|app| {
            app.global::<Operations>().set_cancel_date(date.into());
            self.render_operation_detail(app);
        });
        self.refresh_opening_cost(&loaded);
    }

    /// Shows `errors` below the operation, as those of its cancellation.
    pub(super) fn show_operation_errors(&self, app: &AppWindow, errors: &FormErrors) {
        app.global::<Operations>()
            .set_errors(operation_errors(errors));
    }

    /// Puts the filters and the rows on screen, translated into the current language, keeping
    /// the filters by value and id, then the operation shown.
    pub(super) fn render_operations(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let kind_text = |key: &str| messages.invoke_kind_text(key.into());
        let operations = app.global::<Operations>();
        let mut inner = self.lock();
        let data = &mut inner.operations;
        if !data.shown {
            return;
        }
        let mut kind_names = vec![label("any_kind")];
        kind_names.extend(OperationKind::ALL.iter().map(|kind| kind_text(kind.key())));
        let kind_index = data
            .filter
            .kind
            .and_then(|kind| OperationKind::ALL.iter().position(|item| *item == kind))
            .and_then(|index| i32::try_from(index + 1).ok())
            .unwrap_or(0);
        let mut status_names = vec![label("any_status")];
        status_names.extend(STATUSES.iter().map(|status| label(status.key())));
        let status_index = data
            .filter
            .status
            .and_then(|status| STATUSES.iter().position(|item| *item == status))
            .and_then(|index| i32::try_from(index + 1).ok())
            .unwrap_or(0);
        data.contact_ids = data.contacts.iter().map(|contact| contact.id).collect();
        let mut contact_names = vec![label("any_contact")];
        contact_names.extend(data.contacts.iter().map(|contact| {
            if contact.active {
                SharedString::from(contact.name.as_str())
            } else {
                messages.invoke_inactive_name(contact.name.as_str().into())
            }
        }));
        let contact_index = index_of(&data.contact_ids, data.filter.contact_id, 1);
        let rows: Vec<ModelRc<StandardListViewItem>> = data
            .rows
            .iter()
            .map(|row| {
                model(vec![
                    StandardListViewItem::from(SharedString::from(row.date.as_str())),
                    StandardListViewItem::from(kind_text(row.kind_key)),
                    StandardListViewItem::from(SharedString::from(row.contact.as_str())),
                    StandardListViewItem::from(SharedString::from(row.currency.as_str())),
                    StandardListViewItem::from(SharedString::from(row.memo.as_str())),
                    StandardListViewItem::from(label(row.status_key)),
                ])
            })
            .collect();
        let has_more = data.next_cursor.is_some();
        drop(inner);

        operations.set_kind_names(model(kind_names));
        operations.set_kind_index(kind_index);
        operations.set_status_names(model(status_names));
        operations.set_status_index(status_index);
        operations.set_contact_names(model(contact_names));
        operations.set_contact_index(contact_index);
        operations.set_rows(model(rows));
        operations.set_has_more(has_more);
        self.render_operation_detail(app);
    }

    /// Puts the operation shown on screen, translated into the current language.
    fn render_operation_detail(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let operations = app.global::<Operations>();
        let (view, retrying) = {
            let inner = self.lock();
            let data = &inner.operations;
            let view = data.view.clone();
            let retrying = view
                .as_ref()
                .is_some_and(|view| data.unanswered.contains_key(&view.id));
            (view, retrying)
        };
        operations.set_retrying(retrying);
        let Some(view) = view else {
            operations.set_has_detail(false);
            operations.set_lines(ModelRc::default());
            operations.set_settlements(ModelRc::default());
            operations.set_movements(ModelRc::default());
            operations.set_entry(ModelRc::default());
            return;
        };
        let account_text = |line: &EntryLineView| -> SharedString {
            if line.account_key == "money" && !line.name.is_empty() {
                return line.name.as_str().into();
            }
            let account = messages.invoke_account_text(line.account_key.as_str().into());
            if line.name.is_empty() {
                account
            } else {
                format!("{account} · {}", line.name).into()
            }
        };
        operations.set_kind(view.kind.key().into());
        operations.set_date(view.date.to_string().into());
        operations.set_status(view.status.key().into());
        operations.set_contact(view.contact.as_str().into());
        operations.set_currency(view.currency.as_str().into());
        operations.set_rate(view.rate.clone().unwrap_or_default().into());
        operations.set_memo(view.memo.as_str().into());
        operations.set_reverses(view.cancels_id.is_some());
        operations.set_lines(model(
            view.lines
                .iter()
                .map(|line| OperationLineRow {
                    role: line.role_key.into(),
                    description: line.description.as_str().into(),
                    quantity: line.quantity.as_str().into(),
                    unit_price: line.unit_price.as_str().into(),
                    subtotal: line.subtotal.as_str().into(),
                    tax: line.tax.as_str().into(),
                    total: line.total.as_str().into(),
                    cost: line.cost.as_str().into(),
                })
                .collect(),
        ));
        operations.set_settlements(model(
            view.settlements
                .iter()
                .map(|settlement| MoneyRow {
                    label: settlement.amount.as_str().into(),
                    amount: settlement.paid_base.as_str().into(),
                })
                .collect(),
        ));
        operations.set_movements(model(
            view.movements
                .iter()
                .map(|movement| MoneyRow {
                    label: movement.account.as_str().into(),
                    amount: movement.amount.as_str().into(),
                })
                .collect(),
        ));
        operations.set_entry_date(view.entry_date.to_string().into());
        operations.set_entry(model(
            view.entry
                .iter()
                .map(|line| EntryRow {
                    account: account_text(line),
                    debit: line.debit.as_str().into(),
                    credit: line.credit.as_str().into(),
                })
                .collect(),
        ));
        operations.set_entry_debits(view.entry_debits.as_str().into());
        operations.set_entry_credits(view.entry_credits.as_str().into());
        operations.set_blocked(view.blocked.unwrap_or_default().into());
        operations.set_can_correct(view.correctable);
        operations.set_corrects_cost(view.corrects_cost && !retrying);
        operations.set_other_operations(view.other_operations);
        operations.set_period_closed(view.period_closed);
        operations.set_closed_through(
            view.closed_through
                .map(|date| date.to_string())
                .unwrap_or_default()
                .into(),
        );
        operations.set_serial_tracked(view.serial_tracked);
        operations.set_has_detail(true);
    }

    /// "Cancel" or "Correct" was pressed: the screen asks for a confirmation first.
    fn ask_operation_action(&self, action: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() || Action::of(action).is_none() {
            return;
        }
        let ready = {
            let inner = self.lock();
            let data = &inner.operations;
            data.view.as_ref().is_some_and(|view| {
                view.blocked.is_none() && (action != "correct" || view.correctable)
            }) && (action != "correct" || data.loaded.is_some())
        };
        if !ready {
            return;
        }
        let operations = app.global::<Operations>();
        if action == "correct" {
            let pending = self.pending_correction();
            operations.set_pending_correction(pending.map(Screen::key).unwrap_or_default().into());
            if pending.is_some() {
                return;
            }
        }
        operations.set_result("".into());
        app.global::<OpeningCost>().set_recorded("".into());
        operations.set_errors(OperationErrors::default());
        operations.set_confirming(action.into());
    }

    /// The confirmation was accepted: the operation shown is cancelled, and for "Correct" the
    /// form of its kind opens filled in with it. `busy` guards a second click. A refusal shows
    /// on the screen and reloads the list and the operation; one that comes back after the user
    /// left the screen is a toast. A correction that finishes after the user left opens no form
    /// and says so. When the server did not say whether it cancelled the operation, that one stays
    /// as it was, and confirming again sends the same cancellation.
    fn confirm_operation_action(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let operations = app.global::<Operations>();
        let action = Action::of(&operations.get_confirming());
        operations.set_confirming("".into());
        let Some(action) = action else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        if action == Action::Correct && self.pending_correction().is_some() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (id, kind, key, date, loaded, accounts, kept_rate) = {
            let inner = self.lock();
            let data = &inner.operations;
            let Some(view) = data.view.as_ref().filter(|view| view.blocked.is_none()) else {
                return;
            };
            let Some(loaded) = data.loaded.clone() else {
                return;
            };
            let sent = data.unanswered.get(&view.id);
            let key = sent.map(|sent| sent.key).unwrap_or_default();
            let date = if let Some(sent) = sent {
                sent.date.clone()
            } else if view.period_closed {
                operations.get_cancel_date().trim().to_owned()
            } else {
                view.cancel_date.clone()
            };
            let (id, kind) = (view.id, view.kind);
            let kept_rate = view.rate.clone().filter(|_| view.period_closed);
            (
                id,
                kind,
                key,
                date,
                loaded,
                data.accounts.iter().filter_map(copy).collect::<Vec<_>>(),
                kept_rate,
            )
        };
        operations.set_errors(OperationErrors::default());
        operations.set_result("".into());
        app.set_busy(true);
        app.set_correcting(action == Action::Correct);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        let sent = Unanswered {
            key,
            date: date.clone(),
            loaded: loaded.clone(),
        };
        self.lock().operations.sending = Some((id, sent.clone()));
        self.bridge.spawn_ui(
            async move {
                let done = match action {
                    Action::Correct => correct(&client, key, &loaded, &date, &accounts)
                        .await
                        .map(|correction| Done::Corrected(Box::new(correction))),
                    Action::Cancel => cancel(&client, key, id, kind, &date)
                        .await
                        .map(|posted| Done::Cancelled(Box::new(posted))),
                };
                match done {
                    Ok(done) => Ok(done),
                    Err(PostError::Failed(error)) if may_be_recorded(&error) => {
                        tracing::warn!(%error, "the server did not say whether it cancelled");
                        Ok(Done::Unanswered)
                    }
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result: Result<Done, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                app.set_correcting(false);
                this.lock().operations.sending = None;
                let on_screen = this.lock().operations.shown
                    && Screen::from_key(&app.get_current_screen()) == Some(Screen::Operations);
                match &result {
                    Ok(Done::Unanswered) => {
                        this.lock().operations.unanswered.insert(id, sent);
                    }
                    Ok(_) | Err(Err(_)) => {
                        let settled = {
                            let unanswered = &mut this.lock().operations.unanswered;
                            unanswered.remove(&id).is_some() && unanswered.is_empty()
                        };
                        if settled && app.get_toast_code() == "cancel_unconfirmed" {
                            app.set_toast_code("".into());
                        }
                    }
                    // It says nothing about the cancellation, such as a server that is busy.
                    Err(Ok(_)) => {}
                }
                match result {
                    Ok(Done::Unanswered) => {
                        if on_screen && this.lock().operations.selected == Some(id) {
                            this.load_operation_detail(id);
                        } else {
                            this.fail(UiError::Message {
                                code: "cancel_unconfirmed".to_owned(),
                                fallback: String::new(),
                            });
                        }
                    }
                    Ok(Done::Cancelled(posted)) => {
                        this.show_operation_warnings(&app, &posted);
                        if on_screen {
                            app.global::<Operations>()
                                .set_result(posted.operation.header.date.to_string().into());
                            this.load_operations(true);
                        }
                    }
                    Ok(Done::Corrected(correction)) => {
                        this.show_operation_warnings(&app, &correction.cancellation);
                        if let Some(rate) = kept_rate {
                            push_warning(&app, "correction_rate_kept", rate);
                        }
                        this.open_correction(&app, correction.draft, on_screen);
                    }
                    Err(Err(errors)) => {
                        if on_screen {
                            app.global::<Operations>()
                                .set_errors(operation_errors(&errors));
                            this.load_operations(true);
                        } else {
                            this.fail(left_behind(&errors, Some(Screen::Operations)));
                        }
                    }
                    Err(Ok(error)) => {
                        if on_screen {
                            this.load_operations(true);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// Shows the warnings of a cancellation, such as a money account left below zero.
    fn show_operation_warnings(&self, app: &AppWindow, posted: &PostedOperationResponse) {
        let notes = warning_notes(&posted.warnings, &[], &self.lock().operations.accounts);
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

    /// Keeps `draft` for its screen and, while the user is still on the operations screen
    /// (`on_screen`), opens that screen, where it is put on the form once the screen has loaded.
    /// Otherwise the user is not taken away from what they are doing: a toast says the form
    /// opens the next time they go to its screen.
    fn open_correction(&self, app: &AppWindow, draft: CorrectionDraft, on_screen: bool) {
        let screen = draft.screen();
        let on_view = Screen::from_key(&app.get_current_screen()) == Some(screen);
        self.lock().operations.staged.push(Staged {
            draft,
            waiting: !on_screen && on_view,
        });
        if on_screen {
            app.set_current_screen(screen.key().into());
            self.navigate(screen.key());
        } else {
            let title = app
                .global::<Messages>()
                .invoke_screen_title(screen.key().into());
            self.fail(UiError::Message {
                code: "correction_not_opened".to_owned(),
                fallback: title.into(),
            });
        }
    }

    /// The screen of a corrected form that is not recorded yet: one waiting for its screen, one
    /// on its form, or one parked while another document kind or movement is on that form. `None`
    /// when there is none.
    pub(super) fn pending_correction(&self) -> Option<Screen> {
        let inner = self.lock();
        let data = &inner.operations;
        data.staged
            .first()
            .map(|staged| staged.draft.screen())
            .or(data.on_form.map(|(_, screen)| screen))
            .or_else(|| inner.documents.parked_correction())
            .or_else(|| inner.settlements.parked_correction())
    }

    /// A corrected form was put on `form`, of `screen`.
    pub(super) fn correction_on_form(&self, form: CorrectionForm, screen: Screen) {
        self.lock().operations.on_form = Some((form, screen));
    }

    /// Whether `form` holds a corrected form.
    pub(super) fn holds_correction(&self, form: CorrectionForm) -> bool {
        self.lock()
            .operations
            .on_form
            .is_some_and(|(on, _)| on == form)
    }

    /// `form` was emptied (cleared, recorded or replaced): it no longer holds a corrected form.
    pub(super) fn correction_left_form(&self, form: CorrectionForm) {
        let mut inner = self.lock();
        if inner.operations.on_form.is_some_and(|(on, _)| on == form) {
            inner.operations.on_form = None;
        }
    }

    /// Opens the screen of the corrected form that is not recorded yet.
    fn open_pending_correction(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some(screen) = self.pending_correction() else {
            app.global::<Operations>().set_pending_correction("".into());
            return;
        };
        if screen == Screen::Production {
            app.global::<Orders>().set_showing_recipes(false);
        }
        self.show_parked_correction(&app);
        app.set_current_screen(screen.key().into());
        self.navigate(screen.key());
    }

    /// A screen is being opened: every corrected form kept for later may now go on its form.
    pub(super) fn release_corrections(&self) {
        for staged in &mut self.lock().operations.staged {
            staged.waiting = false;
        }
    }

    /// The oldest corrected form `pick` accepts that is not waiting, if any, without taking it.
    pub(super) fn staged_correction<T>(
        &self,
        pick: impl Fn(&CorrectionDraft) -> Option<T>,
    ) -> Option<T> {
        self.lock()
            .operations
            .staged
            .iter()
            .filter(|staged| !staged.waiting)
            .find_map(|staged| pick(&staged.draft))
    }

    /// Takes the oldest corrected form `fits` accepts that is not waiting, to put it on a form.
    pub(super) fn take_correction(
        &self,
        fits: impl Fn(&CorrectionDraft) -> bool,
    ) -> Option<CorrectionDraft> {
        let mut inner = self.lock();
        let staged = &mut inner.operations.staged;
        let index = staged
            .iter()
            .position(|staged| !staged.waiting && fits(&staged.draft))?;
        Some(staged.remove(index).draft)
    }

    /// Says which parts of a form that outlived a reload (`changed`) are no longer offered.
    pub(super) fn warn_form_changed(&self, app: &AppWindow, changed: &[&str]) {
        self.warn_changed(app, false, changed);
    }

    /// Says which parts of a corrected form (`changed`, `Messages.label-text` keys after
    /// `changed_`) are no longer offered, so its drop-downs show their first entry instead.
    pub(super) fn warn_correction_changed(&self, app: &AppWindow, changed: &[&str]) {
        self.warn_changed(app, true, changed);
    }

    /// [`Controller::warn_correction_changed`] for a `corrected` form, and
    /// [`Controller::warn_form_changed`] for any other.
    pub(super) fn warn_changed(&self, app: &AppWindow, corrected: bool, changed: &[&str]) {
        if changed.is_empty() {
            return;
        }
        let messages = app.global::<Messages>();
        let mut names: Vec<String> = Vec::new();
        for key in changed {
            let name = messages
                .invoke_label_text(format!("changed_{key}").into())
                .to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let code = if corrected {
            "correction_changed"
        } else {
            "form_changed"
        };
        push_warning(app, code, names.join(", "));
    }
}

/// Adds a warning to the ones on screen, unless it is there.
fn push_warning(app: &AppWindow, code: &str, detail: String) {
    let mut warnings: Vec<PostedWarning> = app.get_warnings().iter().collect();
    if warnings
        .iter()
        .any(|warning| warning.code == code && warning.detail == detail.as_str())
    {
        return;
    }
    warnings.push(PostedWarning {
        code: code.into(),
        detail: detail.into(),
        topic: HelpTopic::CancelAndCorrect.key().into(),
    });
    app.set_warnings(model(warnings));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_closed_period_moves_the_cancellation_to_the_first_open_day() {
        let closed = Some(day("2026-03-31"));
        assert_eq!(
            cancel_date(day("2026-04-02"), closed, day("2026-12-19")),
            (false, day("2026-04-02"))
        );
        assert_eq!(
            cancel_date(day("2026-03-10"), closed, day("2026-12-19")),
            (true, day("2026-12-19"))
        );
        assert_eq!(
            cancel_date(day("2026-03-10"), closed, day("2026-03-31")),
            (true, day("2026-04-01"))
        );
        assert_eq!(
            cancel_date(day("2026-03-10"), None, day("2026-12-19")),
            (false, day("2026-03-10"))
        );
    }

    #[test]
    fn cancellations_and_depreciation_are_never_cancelled() {
        assert_eq!(blocked(OperationKind::Sale, OperationStatus::Active), None);
        assert_eq!(
            blocked(OperationKind::Sale, OperationStatus::Cancelled),
            Some("already_cancelled")
        );
        assert_eq!(
            blocked(OperationKind::Cancellation, OperationStatus::Active),
            Some("not_cancellable")
        );
        assert_eq!(
            blocked(OperationKind::Depreciation, OperationStatus::Active),
            Some("not_cancellable")
        );
    }

    #[test]
    fn refusals_carry_their_help() {
        let sale = OperationKind::Sale;
        let refusal = |status: u16, code: &str, message: &str| {
            let error = ClientError::Api {
                status,
                code: code.to_owned(),
                message: message.to_owned(),
                details: None,
            };
            match cancel_refusal(sale, error) {
                PostError::Invalid(errors) => errors,
                PostError::Failed(error) => panic!("{error:?}"),
            }
        };
        let errors = refusal(409, "layer_consumed", "stock was used");
        assert_eq!(errors.get("form"), Some("cancel_layer_consumed"));
        assert_eq!(errors.get("form_help"), Some("inventory_adjustment"));
        let errors = refusal(
            422,
            "validation_error",
            "date must not be before the opening balance",
        );
        assert_eq!(errors.get("date"), Some("before_opening"));
        assert!(matches!(
            cancel_refusal(
                sale,
                ClientError::Api {
                    status: 403,
                    code: "forbidden".to_owned(),
                    message: String::new(),
                    details: None,
                }
            ),
            PostError::Failed(_)
        ));
    }
}
