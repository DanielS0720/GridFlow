//! Collections, payments, transfers between money accounts and the owner's contributions and
//! withdrawals: the forms, the checks made before anything is sent (only the rules the API itself
//! applies), the open receivables and payables a collection or payment settles, and the screen.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use gridflow_api::ops::Warning;
use gridflow_api::ops::money::{OwnerMovementRequest, TransferRequest};
use gridflow_api::ops::settlement::{AllocationRequest, MAX_ALLOCATIONS, SettlementRequest};
use gridflow_api::routes::contacts::ContactDto;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::open_items::OpenItemsQuery;
use gridflow_api::routes::operations::{OperationDetailDto, OperationDto, OperationsQuery};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{Currency, ExchangeRate, Sign, format_amount};
use gridflow_store::{OpenItemKind, OperationKind};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem};
use uuid::Uuid;

use super::catalogs::copy;
use super::documents::{
    DraftKey, FormKey, PostError, PostedDocument, RECENT_LIMIT, RateGuard, amount_text,
    contact_name, date_field, doubt_toast_of, id_at, index_of, left_behind, memo_field, model,
    not_recorded, operation_rows, rate_text, refusal, suggest_rate, today, warning_notes,
};
use super::operations::{CorrectionDraft, CorrectionForm};
use super::startup::FormErrors;
use super::{Controller, DoubtfulForm, FormName, Screen, UiError, parse_money, resolve_error};
use crate::{AppWindow, Messages, OpenItemLine, PostedWarning, SettlementErrors, Settlements};

/// What the screen records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Movement {
    #[default]
    Collection,
    Payment,
    Transfer,
    OwnerContribution,
    OwnerWithdrawal,
}

impl Movement {
    /// Every movement, in the order of the screen's drop-down.
    pub const ALL: [Movement; 5] = [
        Movement::Collection,
        Movement::Payment,
        Movement::Transfer,
        Movement::OwnerContribution,
        Movement::OwnerWithdrawal,
    ];

    /// Its `Settlements.mode` and `Messages.label-text` key.
    pub fn key(self) -> &'static str {
        self.operation_kind().key()
    }

    /// The operations it records.
    pub fn operation_kind(self) -> OperationKind {
        match self {
            Movement::Collection => OperationKind::Collection,
            Movement::Payment => OperationKind::Payment,
            Movement::Transfer => OperationKind::Transfer,
            Movement::OwnerContribution => OperationKind::OwnerContribution,
            Movement::OwnerWithdrawal => OperationKind::OwnerWithdrawal,
        }
    }

    /// The open items it settles: receivables for a collection, payables for a payment.
    pub fn item_kind(self) -> Option<OpenItemKind> {
        match self {
            Movement::Collection => Some(OpenItemKind::Receivable),
            Movement::Payment => Some(OpenItemKind::Payable),
            _ => None,
        }
    }

    fn at(index: i32) -> Movement {
        usize::try_from(index)
            .ok()
            .and_then(|index| Movement::ALL.get(index).copied())
            .unwrap_or_default()
    }

    fn index(self) -> i32 {
        Movement::ALL
            .iter()
            .position(|movement| *movement == self)
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(0)
    }
}

/// An open receivable or payable, ready for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItemRow {
    pub id: Uuid,
    /// The date of the sale, purchase, expense or opening that left it owing.
    pub document_date: NaiveDate,
    /// The contact's name; empty when there is none.
    pub contact: String,
    pub currency: Currency,
    /// What is still owed, in minor units of `currency`.
    pub outstanding: i64,
    pub due_date: Option<NaiveDate>,
}

/// How much of one open item a collection or payment settles, as typed in the item's currency;
/// blank leaves the item out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationForm {
    pub open_item_id: Uuid,
    pub amount: String,
}

/// A collection (receivables) or a payment (payables) as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementForm {
    pub kind: OpenItemKind,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub money_account_id: Option<Uuid>,
    /// The money that moves, in the account's currency. Required when the account is in the base
    /// currency and the items are not; when the account is in the items' currency it must equal
    /// the sum of the allocations, and blank means that sum.
    pub account_amount: String,
    /// Only read when the account is in a foreign currency.
    pub rate: String,
    pub memo: String,
    pub allocations: Vec<AllocationForm>,
}

/// A rate typed in `text`, or its error under `field`.
pub(super) fn rate_field(errors: &mut FormErrors, field: &str, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        errors.add(field, "required");
        None
    } else if ExchangeRate::parse(text).is_err() {
        errors.add(field, "invalid_rate");
        None
    } else {
        Some(text.to_owned())
    }
}

/// The money account `id` names under `field`: required, and one of `accounts`.
pub(super) fn account_field<'a>(
    errors: &mut FormErrors,
    field: &str,
    id: Option<Uuid>,
    accounts: &'a [MoneyAccountDto],
) -> Option<&'a MoneyAccountDto> {
    let Some(id) = id else {
        errors.add(field, "required");
        return None;
    };
    let account = accounts.iter().find(|account| account.id == id);
    if account.is_none() {
        errors.add(field, "unknown_account");
    }
    account
}

/// An amount typed in `text`, in `currency`, greater than zero, or its error under `field`.
fn amount_field(
    errors: &mut FormErrors,
    field: &str,
    text: &str,
    currency: Currency,
) -> Option<i64> {
    parse_money(text, currency, Sign::Positive)
        .map_err(|code| errors.add(field, code))
        .ok()
}

fn allocation_key(index: usize) -> String {
    format!("allocations[{index}].amount")
}

impl SettlementForm {
    /// The collection or payment `detail` recorded (`None` for any other operation, or when the
    /// currency of an item it settled is not in `item_currencies`), as a form dated `date`: its
    /// money account and the money that moved (in the account's currency, `accounts`), its rate,
    /// memo and what it applied to each item, in the item's currency.
    pub fn from_operation(
        detail: &OperationDetailDto,
        item_currencies: &HashMap<Uuid, Currency>,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<SettlementForm> {
        let kind = match detail.header.kind {
            OperationKind::Collection => OpenItemKind::Receivable,
            OperationKind::Payment => OpenItemKind::Payable,
            _ => return None,
        };
        let movement = detail.movements.first()?;
        let account = accounts
            .iter()
            .find(|account| account.id == movement.money_account_id)?;
        let allocations = detail
            .settlements
            .iter()
            .map(|settlement| {
                let currency = item_currencies.get(&settlement.open_item_id)?;
                Some(AllocationForm {
                    open_item_id: settlement.open_item_id,
                    amount: amount_text(settlement.amount, *currency),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(SettlementForm {
            kind,
            date: date.to_owned(),
            money_account_id: Some(account.id),
            account_amount: amount_text(movement.amount, account.currency),
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
            allocations,
        })
    }

    /// "Pay in full": every allocation gets what is still owed on its item.
    pub fn pay_in_full(&mut self, rows: &[OpenItemRow]) {
        for allocation in &mut self.allocations {
            if let Some(row) = rows.iter().find(|row| row.id == allocation.open_item_id) {
                allocation.amount = format_amount(row.outstanding, row.currency);
            }
        }
    }

    /// The allocations typed, read in their items' currencies (`rows`), with their errors keyed
    /// `allocations[i].amount` (or `allocations` for the whole), and the items' currency when
    /// they share one.
    fn allocations(
        &self,
        errors: &mut FormErrors,
        rows: &[OpenItemRow],
    ) -> (Vec<AllocationRequest>, Option<Currency>) {
        let mut allocations = Vec::new();
        let mut currencies = HashSet::new();
        let mut typed = 0;
        for (index, allocation) in self.allocations.iter().enumerate() {
            if allocation.amount.trim().is_empty() {
                continue;
            }
            typed += 1;
            let Some(row) = rows.iter().find(|row| row.id == allocation.open_item_id) else {
                errors.add(allocation_key(index), "unknown_item");
                continue;
            };
            currencies.insert(row.currency);
            match parse_money(&allocation.amount, row.currency, Sign::Positive) {
                Ok(amount) if amount > row.outstanding => {
                    errors.add(allocation_key(index), "exceeds_outstanding");
                }
                Ok(amount) => allocations.push(AllocationRequest {
                    open_item_id: row.id,
                    amount,
                }),
                Err(code) => errors.add(allocation_key(index), code),
            }
        }
        if typed == 0 {
            errors.add("allocations", "no_allocations");
        } else if typed > MAX_ALLOCATIONS {
            errors.add("allocations", "too_many_allocations");
        }
        if currencies.len() > 1 {
            errors.add("allocations", "mixed_currencies");
        }
        let currency = (currencies.len() == 1)
            .then(|| currencies.into_iter().next())
            .flatten();
        (allocations, currency)
    }

    /// The request, or the fields to fix. Each allocation is read in its item's currency
    /// (`rows`); the account amount in the account's (`accounts`). The amount and rate rules are
    /// the API's: an account in the items' currency moves exactly the allocated sum (and takes a
    /// rate when that currency is not the base currency `base`); an account in the base currency
    /// paying foreign items needs the base amount paid and takes no rate (the API values the
    /// difference as an exchange gain or loss and warns about a rate far from the last one); any
    /// other account is refused.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
        rows: &[OpenItemRow],
    ) -> Result<SettlementRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let account = account_field(
            &mut errors,
            "money_account_id",
            self.money_account_id,
            accounts,
        );
        let memo = memo_field(&mut errors, &self.memo);
        let (allocations, document) = self.allocations(&mut errors, rows);
        let mut amount = None;
        let mut rate = None;
        if let (Some(account), Some(document)) = (account, document) {
            if account.currency == document {
                let sum = allocations
                    .iter()
                    .try_fold(0_i64, |sum, allocation| sum.checked_add(allocation.amount));
                amount = match sum {
                    None => {
                        errors.add("allocations", "too_large");
                        None
                    }
                    Some(sum) if self.account_amount.trim().is_empty() => Some(sum),
                    Some(sum) => amount_field(
                        &mut errors,
                        "account_amount",
                        &self.account_amount,
                        account.currency,
                    )
                    .filter(|typed| {
                        let equal = *typed == sum;
                        if !equal {
                            errors.add("account_amount", "amount_mismatch");
                        }
                        equal
                    }),
                };
                if document != base {
                    rate = rate_field(&mut errors, "rate", &self.rate);
                }
            } else if account.currency == base {
                amount = amount_field(&mut errors, "account_amount", &self.account_amount, base);
            } else {
                errors.add("money_account_id", "account_currency");
            }
        }
        match (date, account, amount) {
            (Some(date), Some(account), Some(amount)) if errors.is_empty() => {
                Ok(SettlementRequest {
                    date,
                    money_account_id: account.id,
                    amount,
                    rate,
                    memo,
                    allocations,
                })
            }
            _ => Err(errors),
        }
    }
}

/// Money moved from one money account to another, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferForm {
    pub date: String,
    pub from_account_id: Option<Uuid>,
    pub to_account_id: Option<Uuid>,
    /// In the sending account's currency.
    pub amount_sent: String,
    /// In the receiving account's currency; only read when the two currencies differ.
    pub amount_received: String,
    /// The sending currency's rate to the base currency; only read when neither account is in
    /// the base currency (the API refuses it otherwise).
    pub rate: String,
    pub memo: String,
}

impl TransferForm {
    /// The transfer `detail` recorded (`None` for any other operation), as a form dated `date`:
    /// the account the money left and the one it entered (its two movements), the amounts in
    /// their currencies (`accounts`; the amount received only between currencies), the rate and
    /// the memo.
    pub fn from_operation(
        detail: &OperationDetailDto,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<TransferForm> {
        if detail.header.kind != OperationKind::Transfer {
            return None;
        }
        let account = |id: Uuid| accounts.iter().find(|account| account.id == id);
        let sent = detail
            .movements
            .iter()
            .find(|movement| movement.amount < 0)?;
        let received = detail
            .movements
            .iter()
            .find(|movement| movement.amount > 0)?;
        let (from, to) = (
            account(sent.money_account_id)?,
            account(received.money_account_id)?,
        );
        Some(TransferForm {
            date: date.to_owned(),
            from_account_id: Some(from.id),
            to_account_id: Some(to.id),
            amount_sent: amount_text(sent.amount, from.currency),
            amount_received: if from.currency == to.currency {
                String::new()
            } else {
                amount_text(received.amount, to.currency)
            },
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
        })
    }

    /// The request, or the fields to fix, with the API's rules: two different accounts, the
    /// amount received only between currencies, the rate only when neither account is in the
    /// base currency `base`.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<TransferRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let from = account_field(
            &mut errors,
            "from_account_id",
            self.from_account_id,
            accounts,
        );
        let to = account_field(&mut errors, "to_account_id", self.to_account_id, accounts);
        if let (Some(from), Some(to)) = (from, to)
            && from.id == to.id
        {
            errors.add("to_account_id", "same_account");
        }
        let memo = memo_field(&mut errors, &self.memo);
        let sent = from.and_then(|from| {
            amount_field(&mut errors, "amount_sent", &self.amount_sent, from.currency)
        });
        let mut received = None;
        let mut rate = None;
        if let (Some(from), Some(to)) = (from, to) {
            if from.currency != to.currency {
                received = amount_field(
                    &mut errors,
                    "amount_received",
                    &self.amount_received,
                    to.currency,
                );
            }
            if from.currency != base && to.currency != base {
                rate = rate_field(&mut errors, "rate", &self.rate);
            }
        }
        match (date, from, to, sent) {
            (Some(date), Some(from), Some(to), Some(amount_sent)) if errors.is_empty() => {
                Ok(TransferRequest {
                    date,
                    from_account_id: from.id,
                    to_account_id: to.id,
                    amount_sent,
                    amount_received: received,
                    rate,
                    memo,
                })
            }
            _ => Err(errors),
        }
    }
}

/// Which way the owner's money goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerDirection {
    /// Into the business.
    Contribution,
    /// Out of the business.
    Withdrawal,
}

/// An owner contribution or withdrawal, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerMovementForm {
    pub direction: OwnerDirection,
    pub date: String,
    pub money_account_id: Option<Uuid>,
    /// In the account's currency.
    pub amount: String,
    /// Only read when the account is not in the base currency.
    pub rate: String,
    pub memo: String,
}

impl OwnerMovementForm {
    /// The owner contribution or withdrawal `detail` recorded (`None` for any other operation),
    /// as a form dated `date`: its account, the amount in the account's currency (`accounts`),
    /// the rate and the memo.
    pub fn from_operation(
        detail: &OperationDetailDto,
        accounts: &[MoneyAccountDto],
        date: &str,
    ) -> Option<OwnerMovementForm> {
        let direction = match detail.header.kind {
            OperationKind::OwnerContribution => OwnerDirection::Contribution,
            OperationKind::OwnerWithdrawal => OwnerDirection::Withdrawal,
            _ => return None,
        };
        let movement = detail.movements.first()?;
        let account = accounts
            .iter()
            .find(|account| account.id == movement.money_account_id)?;
        Some(OwnerMovementForm {
            direction,
            date: date.to_owned(),
            money_account_id: Some(account.id),
            amount: amount_text(movement.amount, account.currency),
            rate: rate_text(detail.header.rate.as_deref()),
            memo: detail.header.memo.clone(),
        })
    }

    /// The request, or the fields to fix: the amount in the account's currency, and the rate
    /// only for an account in a currency other than `base`.
    pub fn to_request(
        &self,
        base: Currency,
        accounts: &[MoneyAccountDto],
    ) -> Result<OwnerMovementRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let account = account_field(
            &mut errors,
            "money_account_id",
            self.money_account_id,
            accounts,
        );
        let memo = memo_field(&mut errors, &self.memo);
        let amount = account.and_then(|account| {
            amount_field(&mut errors, "amount", &self.amount, account.currency)
        });
        let rate = account
            .filter(|account| account.currency != base)
            .and_then(|_| rate_field(&mut errors, "rate", &self.rate));
        match (date, account, amount) {
            (Some(date), Some(account), Some(amount)) if errors.is_empty() => {
                Ok(OwnerMovementRequest {
                    date,
                    money_account_id: account.id,
                    amount,
                    rate,
                    memo,
                })
            }
            _ => Err(errors),
        }
    }
}

/// Checks and records the collection or payment `form`; `rows` are the open items it may settle.
/// A `422` about a date before the document it settles lands on the date (matched on the API's
/// message, as for returns: the API has no code of its own for it).
pub async fn post_settlement(
    client: &ApiClient,
    key: DraftKey,
    form: &SettlementForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
    rows: &[OpenItemRow],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts, rows)
        .map_err(PostError::Invalid)?;
    let response = match form.kind {
        OpenItemKind::Receivable => client.collection(key.uuid(), &request).await,
        OpenItemKind::Payable => client.payment(key.uuid(), &request).await,
    };
    response.map(PostedDocument::from).map_err(refusal)
}

/// Checks and records the transfer `form`.
pub async fn post_transfer(
    client: &ApiClient,
    key: DraftKey,
    form: &TransferForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts)
        .map_err(PostError::Invalid)?;
    client
        .transfer(key.uuid(), &request)
        .await
        .map(PostedDocument::from)
        .map_err(refusal)
}

/// Checks and records the owner contribution or withdrawal `form`.
pub async fn post_owner_movement(
    client: &ApiClient,
    key: DraftKey,
    form: &OwnerMovementForm,
    base: Currency,
    accounts: &[MoneyAccountDto],
) -> Result<PostedDocument, PostError> {
    let request = form
        .to_request(base, accounts)
        .map_err(PostError::Invalid)?;
    let response = match form.direction {
        OwnerDirection::Contribution => client.owner_contribution(key.uuid(), &request).await,
        OwnerDirection::Withdrawal => client.owner_withdrawal(key.uuid(), &request).await,
    };
    response.map(PostedDocument::from).map_err(refusal)
}

/// The open receivables or payables (`kind`), by due date as the API lists them, with the date of
/// their document and the name of their contact.
pub async fn open_item_rows(
    client: &ApiClient,
    kind: OpenItemKind,
) -> Result<Vec<OpenItemRow>, ClientError> {
    let contacts = client.contacts().await?.contacts;
    rows_with(client, kind, &contacts).await
}

/// [`open_item_rows`] with the contacts already loaded.
async fn rows_with(
    client: &ApiClient,
    kind: OpenItemKind,
    contacts: &[ContactDto],
) -> Result<Vec<OpenItemRow>, ClientError> {
    let query = OpenItemsQuery { kind, open: true };
    let items = client.open_items(&query).await?.open_items;
    Ok(items
        .iter()
        .filter_map(|item| {
            let currency = Currency::parse(&item.currency).ok()?;
            Some(OpenItemRow {
                id: item.id,
                document_date: item.document_date,
                contact: contact_name(contacts, item.contact_id),
                currency,
                outstanding: item.outstanding,
                due_date: item.due_date,
            })
        })
        .collect())
}

/// The latest operations of `movement`, newest first.
async fn recent_movements(
    client: &ApiClient,
    movement: Movement,
) -> Result<Vec<OperationDto>, ClientError> {
    let query = OperationsQuery {
        kind: Some(movement.operation_kind()),
        from: None,
        to: None,
        status: None,
        contact_id: None,
        limit: Some(RECENT_LIMIT),
        cursor: None,
    };
    Ok(client.operations(&query).await?.operations)
}

/// What the screen loaded.
#[derive(Debug, Default)]
pub(super) struct SettlementData {
    /// The screen was opened since the last sign-in; the lists are empty until its first load.
    shown: bool,
    movement: Movement,
    accounts: Vec<MoneyAccountDto>,
    contacts: Vec<ContactDto>,
    rows: Vec<OpenItemRow>,
    recent: Vec<OperationDto>,
    /// The ids behind the account drop-downs, in order.
    account_ids: Vec<Uuid>,
    /// The ids of the items on screen, in order (the rows they were drawn from).
    item_ids: Vec<Uuid>,
    /// The key of the form.
    key: FormKey,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
    pub(super) rate: RateGuard,
    /// What was typed for the other movements: it goes back, with its key, when its movement is
    /// chosen again. Signing out drops it.
    parked: HashMap<Movement, Parked>,
}

/// The form of a movement that is not on view.
#[derive(Debug)]
struct Parked {
    form: CorrectionDraft,
    /// The items it was typed on, which a retry has to send as they were.
    rows: Vec<OpenItemRow>,
    key: FormKey,
    /// Whether it is a corrected form (§7.7).
    corrected: bool,
    /// Whether its rate is a suggestion that the user has not changed.
    suggested: bool,
}

impl SettlementData {
    /// The forms that nobody knows whether they were recorded, one per movement.
    pub(super) fn doubtful_forms(&self) -> Vec<DoubtfulForm> {
        Movement::ALL
            .into_iter()
            .filter_map(|movement| {
                let on_view = movement == self.movement;
                let key = if on_view {
                    &self.key
                } else {
                    &self.parked.get(&movement)?.key
                };
                key.unanswered().then(|| DoubtfulForm {
                    screen: Screen::Settlements,
                    kind: Some(movement.operation_kind()),
                    on_view,
                })
            })
            .collect()
    }

    /// A movement off view that nobody knows whether it was recorded, if there is one.
    fn parked_in_doubt(&self) -> Option<Movement> {
        Movement::ALL.into_iter().find(|movement| {
            self.parked
                .get(movement)
                .is_some_and(|parked| parked.key.unanswered())
        })
    }

    /// The movement of the parked corrected form, if there is one.
    fn corrected_movement(&self) -> Option<Movement> {
        self.parked
            .iter()
            .find(|(_, parked)| parked.corrected)
            .map(|(movement, _)| *movement)
    }

    /// The screen, if a corrected form is parked on it.
    pub(super) fn parked_correction(&self) -> Option<Screen> {
        self.corrected_movement().map(|_| Screen::Settlements)
    }

    /// The key of the form sent with `sent`, on view or parked.
    fn sent_key(&mut self, sent: DraftKey) -> Option<&mut FormKey> {
        std::iter::once(&mut self.key)
            .chain(self.parked.values_mut().map(|parked| &mut parked.key))
            .find(|key| key.is(sent))
    }
}

/// A form read from the screen.
enum Draft {
    Settlement(SettlementForm, Vec<OpenItemRow>),
    Transfer(TransferForm),
    Owner(OwnerMovementForm),
}

impl Draft {
    /// The form, as [`Controller::put_settlement`] takes it, and the items it was read with.
    fn into_parts(self) -> (CorrectionDraft, Vec<OpenItemRow>) {
        match self {
            Draft::Settlement(form, rows) => (CorrectionDraft::Settlement(form), rows),
            Draft::Transfer(form) => (CorrectionDraft::Transfer(form), Vec::new()),
            Draft::Owner(form) => (CorrectionDraft::Owner(form), Vec::new()),
        }
    }
}

/// What the screen asks for besides the date and the memo, from the chosen accounts.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    amount: Option<&'static str>,
    received: Option<&'static str>,
    rate: Option<&'static str>,
}

fn settlement_errors(errors: &FormErrors) -> SettlementErrors {
    let get = |fields: &[&str]| {
        fields
            .iter()
            .find_map(|field| errors.get(field))
            .unwrap_or_default()
            .into()
    };
    SettlementErrors {
        date: get(&["date"]),
        money_account: get(&["money_account_id", "from_account_id"]),
        to_account: get(&["to_account_id"]),
        amount: get(&["account_amount", "amount_sent", "amount"]),
        received: get(&["amount_received"]),
        rate: get(&["rate"]),
        memo: get(&["memo"]),
        allocations: get(&["allocations"]),
        form: get(&["form"]),
        form_detail: get(&["form_detail"]),
    }
}

/// The movement a corrected draft records, if it is one of this screen's.
fn draft_movement(draft: &CorrectionDraft) -> Option<Movement> {
    match draft {
        CorrectionDraft::Settlement(form) => Some(match form.kind {
            OpenItemKind::Receivable => Movement::Collection,
            OpenItemKind::Payable => Movement::Payment,
        }),
        CorrectionDraft::Transfer(_) => Some(Movement::Transfer),
        CorrectionDraft::Owner(form) => Some(match form.direction {
            OwnerDirection::Contribution => Movement::OwnerContribution,
            OwnerDirection::Withdrawal => Movement::OwnerWithdrawal,
        }),
        _ => None,
    }
}

impl Controller {
    pub(super) fn wire_settlements(&self, app: &AppWindow) {
        let settlements = app.global::<Settlements>();
        let this = self.clone();
        settlements.on_edited(move |field| this.settlement_edited(&field));
        let this = self.clone();
        settlements
            .on_edit_item(move |row, text| this.edit_settlement_item(row, Some(text.as_str())));
        let this = self.clone();
        settlements.on_fill_item(move |row| this.edit_settlement_item(row, None));
        let this = self.clone();
        settlements.on_fill_all(move || this.fill_all_items());
        let this = self.clone();
        settlements.on_post(move || this.post_settlement());
        let this = self.clone();
        settlements.on_clear(move || {
            let stale = this.lock().settlements.key.unsettled();
            this.with_window(|app| {
                this.new_settlement(app);
                this.render_settlements(app);
            });
            if stale || this.staged_correction(draft_movement).is_some() {
                this.reload_settlements();
            }
        });
    }

    /// The shell opened the screen `key`: the settlements screen loads its accounts, its open
    /// items and its latest operations. Coming back keeps what was being typed; an empty form
    /// gives way to one that may be recorded, as that is what a toast sends the user back to.
    pub(super) fn open_settlements(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Settlements) {
            return;
        }
        let first = !std::mem::replace(&mut self.lock().settlements.shown, true);
        self.with_window(|app| {
            if first {
                self.new_settlement(app);
                self.render_settlements(app);
            }
            let doubtful = self.lock().settlements.parked_in_doubt();
            if let Some(movement) = doubtful.filter(|_| self.settlement_free(app)) {
                self.switch_movement(app, movement);
            }
            self.drop_settlement_toast(app);
        });
        self.reload_settlements();
    }

    /// Loads the screen again. A corrected form (§7.7) waiting for it shows its movement first,
    /// if the form on view is free.
    fn reload_settlements(&self) {
        if let Some(movement) = self.staged_correction(draft_movement) {
            self.with_window(|app| {
                if self.settlement_free(app) {
                    self.switch_movement(app, movement);
                }
            });
        }
        self.load_settlements();
    }

    /// Whether nothing is typed on the form, whatever its date, its accounts and its rate, and
    /// nothing sent with it may be recorded.
    fn settlement_free(&self, app: &AppWindow) -> bool {
        let settlements = app.global::<Settlements>();
        let blank = |text: SharedString| text.trim().is_empty();
        blank(settlements.get_memo())
            && blank(settlements.get_amount())
            && blank(settlements.get_received())
            && settlements
                .get_items()
                .iter()
                .all(|item| blank(item.amount))
            && !self.lock().settlements.key.unsettled()
    }

    /// The movements typed and not recorded, on view or parked.
    pub(super) fn typed_settlements(&self, app: &AppWindow) -> Vec<FormName> {
        let typed =
            !self.settlement_free(app) || self.holds_correction(CorrectionForm::Settlements);
        let inner = self.lock();
        let data = &inner.settlements;
        Movement::ALL
            .into_iter()
            .filter(|movement| {
                (typed && *movement == data.movement) || data.parked.contains_key(movement)
            })
            .map(|movement| (Screen::Settlements, Some(movement.operation_kind())))
            .collect()
    }

    /// The parked corrected form, if there is one, goes back on view.
    pub(super) fn show_parked_correction(&self, app: &AppWindow) {
        let corrected = self.lock().settlements.corrected_movement();
        if let Some(movement) = corrected {
            self.switch_movement(app, movement);
        }
    }

    /// The session ended by itself: what is typed stays, with its keys. No answer will come for
    /// what was being sent.
    pub(super) fn suspend_settlements(&self, app: &AppWindow) {
        self.leave_settlements();
        let errors = {
            let data = &mut self.lock().settlements;
            for parked in data.parked.values_mut() {
                parked.key.interrupted();
            }
            data.key.interrupted()
        };
        if let Some(errors) = errors {
            self.show_settlement_errors(app, &errors);
        }
    }

    /// Loads what the movement on screen needs; a load that ends after another one started, the
    /// screen was left or the movement changed is dropped.
    fn load_settlements(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (generation, movement) = {
            let mut inner = self.lock();
            let data = &mut inner.settlements;
            data.generation += 1;
            (data.generation, data.movement)
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let loaded = async {
                    let (accounts, contacts, recent) = tokio::try_join!(
                        client.money_accounts(),
                        client.contacts(),
                        recent_movements(&client, movement),
                    )?;
                    let rows = match movement.item_kind() {
                        Some(kind) => rows_with(&client, kind, &contacts.contacts).await?,
                        None => Vec::new(),
                    };
                    Ok((accounts, contacts, rows, recent))
                };
                loaded.await.map_err(|error: ClientError| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().settlements.generation != generation {
                    return;
                }
                match result {
                    Ok((accounts, contacts, rows, recent)) => {
                        this.with_window(|app| {
                            let free = this.settlement_free(app);
                            let draft = free
                                .then(|| {
                                    this.take_correction(|draft| {
                                        draft_movement(draft) == Some(movement)
                                    })
                                })
                                .flatten();
                            let unsettled = {
                                let data = &mut this.lock().settlements;
                                if draft.is_some() {
                                    data.key.renew();
                                }
                                data.accounts = accounts.money_accounts;
                                data.contacts = contacts.contacts;
                                data.recent = recent;
                                let unsettled = data.key.unsettled();
                                if !unsettled {
                                    data.rows = rows;
                                }
                                unsettled
                            };
                            let settlements = app.global::<Settlements>();
                            let currency = settlements.get_rate_currency();
                            this.render_settlements(app);
                            if let Some(draft) = draft {
                                this.put_settlement(app, &draft, true);
                                this.correction_on_form(
                                    CorrectionForm::Settlements,
                                    Screen::Settlements,
                                );
                            }
                            // It never takes the place of what is being typed or may be recorded.
                            app.global::<Settlements>().set_correction_waiting(
                                this.staged_correction(draft_movement).is_some(),
                            );
                            // Another rate would make it another operation, and the one it has is
                            // still right for the same currency.
                            let same = settlements.get_rate_currency() == currency
                                && !settlements.get_rate().trim().is_empty();
                            if !unsettled && !same {
                                this.ask_for_settlement_rate(app);
                            }
                        });
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Shows the form of `movement`: what is on the form of the one on view is parked, and what was
    /// parked of `movement` comes back.
    fn switch_movement(&self, app: &AppWindow, movement: Movement) {
        let shown = self.lock().settlements.movement;
        if shown == movement {
            return;
        }
        let free = self.settlement_free(app);
        let corrected = self.holds_correction(CorrectionForm::Settlements);
        let draft = self
            .read_settlement(app)
            .filter(|_| !free || corrected)
            .map(Draft::into_parts);
        let back = {
            let data = &mut self.lock().settlements;
            if let Some((form, rows)) = draft {
                let parked = Parked {
                    form,
                    rows,
                    key: data.key,
                    corrected,
                    suggested: data.rate.is_suggestion(),
                };
                data.parked.insert(shown, parked);
            }
            data.movement = movement;
            data.rows.clear();
            data.recent.clear();
            data.parked.remove(&movement)
        };
        let settlements = app.global::<Settlements>();
        settlements.set_mode(movement.key().into());
        settlements.set_items(ModelRc::default());
        self.new_settlement(app);
        if let Some(back) = &back {
            self.lock().settlements.rows.clone_from(&back.rows);
        }
        self.render_settlements(app);
        let Some(back) = back else {
            self.refresh_doubt_toast(app);
            return;
        };
        self.put_settlement(app, &back.form, back.corrected);
        {
            let data = &mut self.lock().settlements;
            data.key = back.key;
            data.rate.restore(back.suggested);
        }
        settlements.set_errors(settlement_errors(&back.key.mark(FormErrors::default())));
        if back.corrected {
            self.correction_on_form(CorrectionForm::Settlements, Screen::Settlements);
        }
        self.drop_settlement_toast(app);
        self.refresh_doubt_toast(app);
    }

    /// Drops the toast that sends the user back to a form of this screen that may be recorded,
    /// once that form is on view, unless it is about one of another movement.
    fn drop_settlement_toast(&self, app: &AppWindow) {
        if doubt_toast_of(app, Screen::Settlements.key())
            && self.lock().settlements.parked_in_doubt().is_none()
        {
            app.set_toast_code("".into());
        }
    }

    /// Puts `draft` on the form, if the screen shows its movement: the accounts by id, the
    /// amounts, the rate (kept from later suggestions), the memo and, for a collection or a
    /// payment, the amount applied to each item it settled. The warning about what is no longer
    /// offered says whether it is a `corrected` form (§7.7).
    fn put_settlement(&self, app: &AppWindow, draft: &CorrectionDraft, corrected: bool) {
        let settlements = app.global::<Settlements>();
        let items = settlements.get_items();
        let (account_index, to_index, item_ids, changed) = {
            let mut inner = self.lock();
            let data = &mut inner.settlements;
            if draft_movement(draft) != Some(data.movement) {
                return;
            }
            data.rate.typed();
            let (from, to) = match draft {
                CorrectionDraft::Settlement(form) => (form.money_account_id, None),
                CorrectionDraft::Transfer(form) => (form.from_account_id, form.to_account_id),
                CorrectionDraft::Owner(form) => (form.money_account_id, None),
                _ => (None, None),
            };
            let gone = |id: Option<Uuid>| id.is_some_and(|id| !data.account_ids.contains(&id));
            let mut changed = Vec::new();
            if gone(from) || gone(to) {
                changed.push("account");
            }
            if let CorrectionDraft::Settlement(form) = draft
                && form
                    .allocations
                    .iter()
                    .any(|allocation| !data.item_ids.contains(&allocation.open_item_id))
            {
                changed.push("item");
            }
            (
                index_of(&data.account_ids, from, 0),
                index_of(&data.account_ids, to, 0),
                data.item_ids.clone(),
                changed,
            )
        };
        let (date, memo, amount, received, rate) = match draft {
            CorrectionDraft::Settlement(form) => (
                &form.date,
                &form.memo,
                form.account_amount.as_str(),
                "",
                &form.rate,
            ),
            CorrectionDraft::Transfer(form) => (
                &form.date,
                &form.memo,
                form.amount_sent.as_str(),
                form.amount_received.as_str(),
                &form.rate,
            ),
            CorrectionDraft::Owner(form) => {
                (&form.date, &form.memo, form.amount.as_str(), "", &form.rate)
            }
            _ => return,
        };
        settlements.set_date(date.as_str().into());
        settlements.set_memo(memo.as_str().into());
        settlements.set_account_index(account_index);
        settlements.set_to_account_index(to_index);
        settlements.set_amount(amount.into());
        settlements.set_received(received.into());
        settlements.set_rate(rate.as_str().into());
        if let CorrectionDraft::Settlement(form) = draft {
            for (row, id) in item_ids.iter().enumerate() {
                if let Some(mut item) = items.row_data(row) {
                    item.amount = form
                        .allocations
                        .iter()
                        .find(|allocation| allocation.open_item_id == *id)
                        .map(|allocation| allocation.amount.as_str())
                        .unwrap_or_default()
                        .into();
                    item.amount_error = "".into();
                    items.set_row_data(row, item);
                }
            }
        }
        settlements.set_errors(SettlementErrors::default());
        self.refresh_settlement(app);
        self.warn_changed(app, corrected, &changed);
    }

    /// Another screen opened: loads and rate suggestions still running are dropped.
    pub(super) fn leave_settlements(&self) {
        let mut inner = self.lock();
        inner.settlements.generation += 1;
        inner.settlements.rate.pause();
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_settlements(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.settlements;
            let generation = data.generation + 1;
            let mut rate = std::mem::take(&mut data.rate);
            rate.invalidate();
            *data = SettlementData {
                generation,
                rate,
                ..SettlementData::default()
            };
        }
        let settlements = app.global::<Settlements>();
        settlements.set_mode_names(ModelRc::default());
        settlements.set_mode_index(0);
        settlements.set_mode(Movement::default().key().into());
        settlements.set_account_names(ModelRc::default());
        settlements.set_items(ModelRc::default());
        settlements.set_recent_rows(ModelRc::default());
        settlements.set_errors(SettlementErrors::default());
        settlements.set_correction_waiting(false);
    }

    /// Puts a new, empty form for the movement on screen: today, nothing applied.
    fn new_settlement(&self, app: &AppWindow) {
        self.correction_left_form(CorrectionForm::Settlements);
        let base = self.base_currency().map(|base| base.code()).unwrap_or("");
        {
            let data = &mut self.lock().settlements;
            data.key.renew();
            data.rate.invalidate();
        }
        let settlements = app.global::<Settlements>();
        settlements.set_base_currency(base.into());
        settlements.set_date(today().into());
        settlements.set_memo("".into());
        settlements.set_amount("".into());
        settlements.set_received("".into());
        settlements.set_rate("".into());
        let items = settlements.get_items();
        for row in 0..items.row_count() {
            if let Some(mut item) = items.row_data(row) {
                item.amount = "".into();
                item.amount_error = "".into();
                items.set_row_data(row, item);
            }
        }
        settlements.set_errors(SettlementErrors::default());
        settlements.set_correction_waiting(false);
    }

    /// Puts the loaded accounts, items and operations on screen, translated into the current
    /// language, keeping the chosen accounts and the typed amounts by id. A warning names what a
    /// typed form could not keep.
    pub(super) fn render_settlements(&self, app: &AppWindow) {
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let settlements = app.global::<Settlements>();
        let typed: Vec<OpenItemLine> = settlements.get_items().iter().collect();
        let free = self.settlement_free(app);
        let mut inner = self.lock();
        let data = &mut inner.settlements;
        if !data.shown {
            return;
        }
        let from = id_at(&data.account_ids, settlements.get_account_index(), 0);
        let to = id_at(&data.account_ids, settlements.get_to_account_index(), 0);
        let typed: HashMap<Uuid, (SharedString, SharedString)> = data
            .item_ids
            .iter()
            .zip(&typed)
            .map(|(id, item)| (*id, (item.amount.clone(), item.amount_error.clone())))
            .collect();
        let accounts: Vec<&MoneyAccountDto> = data.accounts.iter().filter(|a| a.active).collect();
        data.account_ids = accounts.iter().map(|account| account.id).collect();
        let account_names: Vec<SharedString> = accounts
            .iter()
            .map(|account| format!("{} ({})", account.name, account.currency.code()).into())
            .collect();
        data.item_ids = data.rows.iter().map(|row| row.id).collect();
        let items: Vec<OpenItemLine> = data
            .rows
            .iter()
            .map(|row| OpenItemLine {
                document_date: row.document_date.to_string().into(),
                due_date: row
                    .due_date
                    .map(|date| date.to_string())
                    .unwrap_or_default()
                    .into(),
                contact: row.contact.as_str().into(),
                currency: row.currency.code().into(),
                outstanding: format_amount(row.outstanding, row.currency).into(),
                amount: typed
                    .get(&row.id)
                    .map(|(amount, _)| amount.clone())
                    .unwrap_or_default(),
                amount_error: typed
                    .get(&row.id)
                    .map(|(_, error)| error.clone())
                    .unwrap_or_default(),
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
        let from_index = index_of(&data.account_ids, from, 0);
        let to_index = index_of(&data.account_ids, to, 0);
        let movement = data.movement;
        let gone = |id: Option<Uuid>| id.is_some_and(|id| !data.account_ids.contains(&id));
        let mut changed = Vec::new();
        if !free && (gone(from) || (movement == Movement::Transfer && gone(to))) {
            changed.push("account");
        }
        if typed
            .iter()
            .any(|(id, (amount, _))| !amount.trim().is_empty() && !data.item_ids.contains(id))
        {
            changed.push("item");
        }
        drop(inner);

        settlements.set_mode_names(model(
            Movement::ALL
                .iter()
                .map(|movement| label(movement.key()))
                .collect(),
        ));
        settlements.set_mode_index(movement.index());
        settlements.set_mode(movement.key().into());
        settlements.set_account_names(model(account_names));
        settlements.set_account_index(from_index);
        settlements.set_to_account_index(to_index);
        settlements.set_items(model(items));
        settlements.set_recent_rows(model(recent));
        self.refresh_settlement(app);
        self.warn_form_changed(app, &changed);
    }

    /// The account chosen in the drop-down at `index`, if any.
    fn settlement_account(&self, index: i32) -> Option<MoneyAccountDto> {
        let inner = self.lock();
        let data = &inner.settlements;
        id_at(&data.account_ids, index, 0)
            .and_then(|id| data.accounts.iter().find(|account| account.id == id))
            .and_then(copy)
    }

    /// The currency of the items that have an amount typed, or of every item when none has one,
    /// when they share one.
    fn items_currency(&self, app: &AppWindow) -> Option<Currency> {
        let typed: Vec<OpenItemLine> = app.global::<Settlements>().get_items().iter().collect();
        let inner = self.lock();
        let rows = &inner.settlements.rows;
        let mut chosen: HashSet<Currency> = rows
            .iter()
            .zip(&typed)
            .filter(|(_, item)| !item.amount.trim().is_empty())
            .map(|(row, _)| row.currency)
            .collect();
        if chosen.is_empty() {
            chosen = rows.iter().map(|row| row.currency).collect();
        }
        (chosen.len() == 1)
            .then(|| chosen.into_iter().next())
            .flatten()
    }

    /// What the form asks for, from the movement, the chosen accounts and the base currency.
    fn asked(&self, app: &AppWindow) -> Asked {
        let settlements = app.global::<Settlements>();
        let movement = self.lock().settlements.movement;
        let Some(base) = self.base_currency() else {
            return Asked::default();
        };
        let from = self
            .settlement_account(settlements.get_account_index())
            .map(|account| account.currency);
        match movement {
            Movement::Collection | Movement::Payment => {
                let documents = self.items_currency(app);
                // Only what the API takes for this account and these items: a rate for a
                // foreign account in the items' currency, the base amount for a base-currency
                // account paying foreign items.
                match (from, documents) {
                    (Some(account), Some(documents)) if account != documents && account == base => {
                        Asked {
                            amount: Some(account.code()),
                            ..Asked::default()
                        }
                    }
                    (Some(account), Some(documents)) if account == documents && account != base => {
                        Asked {
                            rate: Some(account.code()),
                            ..Asked::default()
                        }
                    }
                    _ => Asked::default(),
                }
            }
            Movement::Transfer => {
                let to = self
                    .settlement_account(settlements.get_to_account_index())
                    .map(|account| account.currency);
                let received = match (from, to) {
                    (Some(from), Some(to)) if from != to => Some(to.code()),
                    _ => None,
                };
                let rate = match (from, to) {
                    (Some(from), Some(to)) if from != base && to != base => Some(from.code()),
                    _ => None,
                };
                Asked {
                    amount: Some(from.map(|from| from.code()).unwrap_or("")),
                    received,
                    rate,
                }
            }
            Movement::OwnerContribution | Movement::OwnerWithdrawal => Asked {
                amount: Some(from.map(|from| from.code()).unwrap_or("")),
                received: None,
                rate: from.filter(|from| *from != base).map(|from| from.code()),
            },
        }
    }

    /// Shows the fields the form asks for and the sum applied.
    fn refresh_settlement(&self, app: &AppWindow) {
        let settlements = app.global::<Settlements>();
        let asked = self.asked(app);
        settlements.set_show_amount(asked.amount.is_some());
        settlements.set_amount_currency(asked.amount.unwrap_or("").into());
        settlements.set_show_received(asked.received.is_some());
        settlements.set_received_currency(asked.received.unwrap_or("").into());
        settlements.set_show_rate(asked.rate.is_some());
        settlements.set_rate_currency(asked.rate.unwrap_or("").into());
        let allocated = self.read_settlement(app).and_then(|draft| match draft {
            Draft::Settlement(form, rows) => {
                let mut errors = FormErrors::default();
                let (allocations, currency) = form.allocations(&mut errors, &rows);
                let sum = allocations
                    .iter()
                    .try_fold(0_i64, |sum, allocation| sum.checked_add(allocation.amount));
                match (errors.is_empty(), currency, sum) {
                    (true, Some(currency), Some(sum)) => Some(format!(
                        "{} {}",
                        format_amount(sum, currency),
                        currency.code()
                    )),
                    _ => None,
                }
            }
            _ => None,
        });
        settlements.set_allocated_text(allocated.unwrap_or_else(|| "—".to_owned()).into());
    }

    /// The amounts changed: the fields asked for follow the items' currency, and a rate field
    /// that just appeared asks for a suggestion.
    fn refresh_and_ask(&self, app: &AppWindow) {
        let had_rate = app.global::<Settlements>().get_show_rate();
        self.refresh_settlement(app);
        if !had_rate && app.global::<Settlements>().get_show_rate() {
            self.ask_for_settlement_rate(app);
        }
    }

    /// A field changed: another movement shows its own form and loads what it needs; the fields
    /// asked for follow the accounts; a new date or account asks for a suggested rate.
    fn settlement_edited(&self, field: &str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let settlements = app.global::<Settlements>();
        match field {
            "mode" => {
                let movement = Movement::at(settlements.get_mode_index());
                if self.lock().settlements.movement != movement {
                    self.switch_movement(&app, movement);
                    self.load_settlements();
                }
            }
            "rate" => self.lock().settlements.rate.typed(),
            "date" | "account" | "to_account" => {
                self.refresh_settlement(&app);
                self.ask_for_settlement_rate(&app);
            }
            _ => {}
        }
        self.refresh_settlement(&app);
    }

    /// Asks for the suggested rate (§7.2) of the currency the form asks a rate for, on its date,
    /// unless the user typed one. A suggestion that comes back after the date, the accounts or
    /// the rate changed again is dropped ([`RateGuard`]).
    fn ask_for_settlement_rate(&self, app: &AppWindow) {
        let settlements = app.global::<Settlements>();
        let (request, movement) = {
            let mut inner = self.lock();
            let data = &mut inner.settlements;
            (data.rate.ask(), data.movement)
        };
        if request.clear_suggestion {
            settlements.set_rate("".into());
        }
        if !settlements.get_show_rate() || !settlements.get_rate().trim().is_empty() {
            return;
        }
        let Ok(currency) = Currency::parse(settlements.get_rate_currency().as_str()) else {
            return;
        };
        let Ok(date) = NaiveDate::parse_from_str(settlements.get_date().trim(), "%Y-%m-%d") else {
            return;
        };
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
                    let settlements = app.global::<Settlements>();
                    let field = settlements.get_rate();
                    let accepted = {
                        let mut inner = this.lock();
                        let data = &mut inner.settlements;
                        data.shown
                            && data.movement == movement
                            && data.rate.accept(request.ticket, &field)
                    };
                    if accepted {
                        settlements.set_rate(rate.into());
                    }
                });
            },
        );
    }

    /// The user typed `text` as the amount applied to item `row`, or asked for its whole
    /// outstanding amount (`None`).
    fn edit_settlement_item(&self, row: i32, text: Option<&str>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let items = app.global::<Settlements>().get_items();
        let Some((index, mut item)) = usize::try_from(row)
            .ok()
            .and_then(|index| Some((index, items.row_data(index)?)))
        else {
            return;
        };
        let amount = match text {
            Some(text) => text.to_owned(),
            None => {
                let inner = self.lock();
                let data = &inner.settlements;
                let Some(row) = data
                    .item_ids
                    .get(index)
                    .and_then(|id| data.rows.iter().find(|row| row.id == *id))
                else {
                    return;
                };
                format_amount(row.outstanding, row.currency)
            }
        };
        item.amount = amount.into();
        item.amount_error = "".into();
        items.set_row_data(index, item);
        self.refresh_and_ask(&app);
    }

    /// "Everything in full": every item gets its whole outstanding amount.
    fn fill_all_items(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let Some(Draft::Settlement(mut form, rows)) = self.read_settlement(&app) else {
            return;
        };
        let currency_of = |id: Uuid| rows.iter().find(|row| row.id == id).map(|row| row.currency);
        // One payment settles items of one currency: the currency of the first item with an
        // amount, or of the first item.
        let currency = form
            .allocations
            .iter()
            .find(|allocation| !allocation.amount.trim().is_empty())
            .or(form.allocations.first())
            .and_then(|allocation| currency_of(allocation.open_item_id));
        form.pay_in_full(&rows);
        let items = app.global::<Settlements>().get_items();
        for (index, allocation) in form.allocations.iter().enumerate() {
            if currency_of(allocation.open_item_id) != currency {
                continue;
            }
            if let Some(mut item) = items.row_data(index) {
                item.amount = allocation.amount.as_str().into();
                item.amount_error = "".into();
                items.set_row_data(index, item);
            }
        }
        self.refresh_and_ask(&app);
    }

    /// The form on screen, with only the fields it asks for.
    fn read_settlement(&self, app: &AppWindow) -> Option<Draft> {
        let settlements = app.global::<Settlements>();
        let typed: Vec<OpenItemLine> = settlements.get_items().iter().collect();
        let inner = self.lock();
        let data = &inner.settlements;
        if !data.shown {
            return None;
        }
        let shown = |show: bool, text: SharedString| -> String {
            if show { text.into() } else { String::new() }
        };
        let account = id_at(&data.account_ids, settlements.get_account_index(), 0);
        let date: String = settlements.get_date().into();
        let memo: String = settlements.get_memo().into();
        let rate = shown(settlements.get_show_rate(), settlements.get_rate());
        let amount = shown(settlements.get_show_amount(), settlements.get_amount());
        let draft = match data.movement {
            Movement::Collection | Movement::Payment => {
                let kind = data.movement.item_kind()?;
                let allocations = data
                    .item_ids
                    .iter()
                    .zip(&typed)
                    .map(|(id, item)| AllocationForm {
                        open_item_id: *id,
                        amount: item.amount.as_str().into(),
                    })
                    .collect();
                Draft::Settlement(
                    SettlementForm {
                        kind,
                        date,
                        money_account_id: account,
                        account_amount: amount,
                        rate,
                        memo,
                        allocations,
                    },
                    data.rows.clone(),
                )
            }
            Movement::Transfer => Draft::Transfer(TransferForm {
                date,
                from_account_id: account,
                to_account_id: id_at(&data.account_ids, settlements.get_to_account_index(), 0),
                amount_sent: amount,
                amount_received: shown(settlements.get_show_received(), settlements.get_received()),
                rate,
                memo,
            }),
            Movement::OwnerContribution | Movement::OwnerWithdrawal => {
                Draft::Owner(OwnerMovementForm {
                    direction: if data.movement == Movement::OwnerContribution {
                        OwnerDirection::Contribution
                    } else {
                        OwnerDirection::Withdrawal
                    },
                    date,
                    money_account_id: account,
                    amount,
                    rate,
                    memo,
                })
            }
        };
        Some(draft)
    }

    /// Shows `errors` on the fields and on each item.
    fn show_settlement_errors(&self, app: &AppWindow, errors: &FormErrors) {
        let settlements = app.global::<Settlements>();
        settlements.set_errors(settlement_errors(errors));
        let items = settlements.get_items();
        for row in 0..items.row_count() {
            if let Some(mut item) = items.row_data(row) {
                item.amount_error = errors
                    .get(&format!("allocations[{row}].amount"))
                    .unwrap_or_default()
                    .into();
                items.set_row_data(row, item);
            }
        }
    }

    /// Shows the warnings of a posted movement: a rate far from the last one, an account left
    /// below zero (also by an owner withdrawal).
    fn show_settlement_warnings(&self, app: &AppWindow, warnings: &[Warning]) {
        let notes = warning_notes(warnings, &[], &self.lock().settlements.accounts);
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

    /// Records the form on screen, like [`Controller::post_document`]: `busy` guards a second
    /// click, the warnings are shown, a new form starts and the lists reload; a refusal that comes
    /// back after the user left the screen is a toast. While the form is or may be recorded, a
    /// reload leaves its items alone, so that a retry sends the same ones.
    fn post_settlement(&self) {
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
        let Some(draft) = self.read_settlement(&app) else {
            return;
        };
        let (key, accounts) = {
            let mut inner = self.lock();
            let data = &mut inner.settlements;
            (
                data.key.send(),
                data.accounts.iter().filter_map(copy).collect::<Vec<_>>(),
            )
        };
        self.show_settlement_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let posted = match &draft {
                    Draft::Settlement(form, rows) => {
                        post_settlement(&client, key, form, base, &accounts, rows).await
                    }
                    Draft::Transfer(form) => {
                        post_transfer(&client, key, form, base, &accounts).await
                    }
                    Draft::Owner(form) => {
                        post_owner_movement(&client, key, form, base, &accounts).await
                    }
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
                    let data = &mut this.lock().settlements;
                    (data.key.is(key), data.sent_key(key).is_some())
                };
                let on_screen = still_shown
                    && Screen::from_key(&app.get_current_screen()) == Some(Screen::Settlements);
                match result {
                    Ok(posted) => {
                        this.show_settlement_warnings(&app, &posted.warnings);
                        this.lock()
                            .settlements
                            .parked
                            .retain(|_, parked| !parked.key.is(key));
                        if still_shown {
                            // The settled rows are gone until the reload lands, so they cannot
                            // be posted twice.
                            this.lock().settlements.rows.clear();
                            this.new_settlement(&app);
                            this.render_settlements(&app);
                            if on_screen {
                                this.reload_settlements();
                            }
                        }
                    }
                    Err(Err(errors)) => {
                        let errors = this.settlement_answered(key, |key| key.refused(errors));
                        if still_shown {
                            this.show_settlement_errors(&app, &errors);
                        }
                        if on_screen {
                            // A refusal may come from items settled or cancelled meanwhile: the
                            // reload keeps the typed amounts and their errors by id.
                            this.load_settlements();
                        } else {
                            let kept = kept.then_some(Screen::Settlements);
                            this.fail(left_behind(&errors, kept));
                        }
                    }
                    Err(Ok(error)) => {
                        let errors = this.settlement_answered(key, FormKey::failed);
                        if still_shown {
                            this.show_settlement_errors(&app, &errors);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// Tells the form sent with `sent`, on view or parked, how it went; one that is gone has
    /// nothing left to keep.
    fn settlement_answered(
        &self,
        sent: DraftKey,
        answer: impl FnOnce(&mut FormKey) -> FormErrors,
    ) -> FormErrors {
        match self.lock().settlements.sent_key(sent) {
            Some(key) => answer(key),
            None => answer(&mut FormKey::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movements_map_to_drop_down_indices_and_keys() {
        for (index, movement) in Movement::ALL.iter().enumerate() {
            assert_eq!(Movement::at(i32::try_from(index).unwrap()), *movement);
            assert_eq!(movement.index(), i32::try_from(index).unwrap());
        }
        assert_eq!(Movement::at(-1), Movement::Collection);
        assert_eq!(Movement::at(9), Movement::Collection);
        assert_eq!(Movement::OwnerWithdrawal.key(), "owner_withdrawal");
        assert_eq!(Movement::Payment.item_kind(), Some(OpenItemKind::Payable));
        assert_eq!(Movement::Transfer.item_kind(), None);
    }
}
