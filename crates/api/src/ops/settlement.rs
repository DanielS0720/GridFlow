//! Paying payables and collecting receivables: the journal lines, settlement rows, money
//! movement and updated open items of one payment or collection, whether it is its own
//! operation ([`collection`], [`payment`]) or the cash side of a document.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, Currency, EntryBuilder, ExchangeRate, Money, OpenBalance, SystemAccount, convert,
    settle, split_paid,
};
use gridflow_store::{
    MoneyAccount, MoneyMovement, OpenItem, OpenItemKind, OperationKind, SettlementRow, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::invalid;
use crate::ops::fx_check::{implied_rate, rate_warning};
use crate::ops::{Posted, PostingContext, Warning, checked_sum, parse_rate, referenced};
use crate::validate;

/// The most open items one collection or payment may settle.
pub const MAX_ALLOCATIONS: usize = 100;

/// A collection of receivables or a payment of payables, from one money account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettlementRequest {
    /// After the last closed period, not before the opening balance and not before the date of
    /// the document of any open item it settles.
    pub date: NaiveDate,
    /// An active money account, in the currency of the open items or in the base currency.
    pub money_account_id: Uuid,
    /// How much money moves, in minor units of the money account's currency. When the account is
    /// in the open items' currency it must equal the sum of the allocations; otherwise it is the
    /// base-currency value paid, and the exchange difference to what the items were carried at is
    /// posted as an exchange gain or loss.
    #[schema(example = 116000)]
    pub amount: i64,
    /// The exchange rate to the base currency of the day of the payment, a decimal string with up
    /// to 6 decimals. Required when the money account is in a foreign currency, refused when it
    /// is in the base currency.
    #[schema(example = "18.000000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// 1 to 100 open items, each at most once.
    pub allocations: Vec<AllocationRequest>,
}

/// How much of one open item a collection or payment settles.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AllocationRequest {
    /// An open item of the right kind (receivable to collect, payable to pay) that is still
    /// open. All the items of a request are in one currency.
    pub open_item_id: Uuid,
    /// Greater than zero and at most what is outstanding, in minor units of the open item's
    /// currency.
    #[schema(example = 58000)]
    pub amount: i64,
}

/// Collects receivables: validate → begin → read the money account and lock the open items →
/// plan → check the date against the documents the items belong to → record → settlements,
/// money movement and open items → commit.
pub async fn collection(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: SettlementRequest,
) -> Result<Posted, ApiError> {
    settle_items(
        store,
        user_id,
        OpenItemKind::Receivable,
        OperationKind::Collection,
        request,
    )
    .await
}

/// Pays payables, in the same steps as [`collection`].
pub async fn payment(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: SettlementRequest,
) -> Result<Posted, ApiError> {
    settle_items(
        store,
        user_id,
        OpenItemKind::Payable,
        OperationKind::Payment,
        request,
    )
    .await
}

/// The operation's currency is the money account's: `amount` and the movement are in it, and
/// `rate` is its rate to the base currency, which only exists for a foreign account in the items'
/// currency. The contact is the items' when they all share one.
async fn settle_items(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    item_kind: OpenItemKind,
    op_kind: OperationKind,
    request: SettlementRequest,
) -> Result<Posted, ApiError> {
    let what = match item_kind {
        OpenItemKind::Receivable => "collection",
        OpenItemKind::Payable => "payment",
    };
    if request.allocations.is_empty() || request.allocations.len() > MAX_ALLOCATIONS {
        return invalid(&format!(
            "a {what} needs 1 to {MAX_ALLOCATIONS} allocations"
        ));
    }
    let memo = validate::memo(request.memo.as_deref())?;
    let rate = request.rate.as_deref().map(parse_rate).transpose()?;

    let mut ctx = PostingContext::begin(store, user_id).await?;
    ctx.check_date(request.date)?;
    let account = referenced(
        ctx.tx.money_account(request.money_account_id).await,
        "money_account_id",
    )?;
    let ids: Vec<Uuid> = request
        .allocations
        .iter()
        .map(|allocation| allocation.open_item_id)
        .collect();
    let locked: HashMap<Uuid, OpenItem> =
        referenced(ctx.tx.lock_open_items(&ids).await, "open_item_id")?
            .into_iter()
            .map(|item| (item.id, item))
            .collect();
    let mut items = Vec::with_capacity(request.allocations.len());
    for allocation in &request.allocations {
        let item = locked
            .get(&allocation.open_item_id)
            .ok_or_else(|| ApiError::Backend("lock_open_items skipped an open item".into()))?;
        items.push((item.clone(), allocation.amount));
    }

    let mut entry = EntryBuilder::new(request.date, memo.clone());
    let pending = plan_settlement(
        &mut entry,
        ctx.base(),
        item_kind,
        &account,
        request.amount,
        rate,
        &items,
    )?;
    let documents: Vec<Uuid> = items.iter().map(|(item, _)| item.operation_id).collect();
    let dates = ctx.tx.operation_dates(&documents).await?;
    for document in &documents {
        let dated = dates.get(document).ok_or_else(|| {
            ApiError::Backend("operation_dates skipped the document of an open item".into())
        })?;
        if request.date < *dated {
            return Err(ApiError::BeforeSourceDate(
                "date must not be before the date of the document it settles",
            ));
        }
    }
    let document = items[0].0.currency;
    let warning = rate_check(
        &mut ctx,
        request.date,
        (&account, request.amount),
        rate,
        document,
        &pending,
    )
    .await?;
    if let Some(warning) = warning {
        ctx.warn(warning);
    }
    let contact_id = items[0].0.contact_id;
    let contact_id = items
        .iter()
        .all(|(item, _)| item.contact_id == contact_id)
        .then_some(contact_id)
        .flatten();
    let mut op = ctx.new_operation(
        op_kind,
        request.date,
        contact_id,
        account.currency,
        rate,
        memo,
    );
    ctx.record(&mut op, &[], entry).await?;
    write_settlement(&mut ctx, op.id, pending).await?;
    ctx.finish(op.id).await
}

/// The `rate_deviation` warning of a collection or payment of `document` items, if it has one.
///
/// The rate to check is the one the money account's currency says: `rate` when the account is
/// in the foreign document currency, and the rate implied by `amount` of base currency paid for
/// what the allocations settle when it is in the base currency. A base-currency document has no
/// rate. If no rate was ever recorded for the currency, the reference is the rate the items are
/// carried at. It must run before [`PostingContext::record`], so that the operation is not its own
/// reference.
async fn rate_check(
    ctx: &mut PostingContext,
    date: NaiveDate,
    (account, amount): (&MoneyAccount, i64),
    rate: Option<ExchangeRate>,
    document: Currency,
    pending: &PendingSettlement,
) -> Result<Option<Warning>, ApiError> {
    let base = ctx.base();
    if document == base {
        return Ok(None);
    }
    let allocated = checked_sum(
        pending
            .allocations
            .iter()
            .map(|allocation| allocation.amount),
    )?;
    let checked = match (account.currency == document, rate) {
        (true, Some(rate)) => rate,
        (false, None) => implied_rate(amount, base, allocated, document)?,
        _ => return Ok(None),
    };
    let carried = checked_sum(
        pending
            .allocations
            .iter()
            .map(|allocation| allocation.carrying_base),
    )?;
    let carried_rate = implied_rate(carried, base, allocated, document).ok();
    rate_warning(ctx, document, date, checked, carried_rate).await
}

/// One allocation, computed but not yet written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAllocation {
    pub open_item_id: Uuid,
    pub amount: i64,
    pub carrying_base: i64,
    pub paid_base: i64,
    pub vat_base: i64,
}

/// What [`plan_settlement`] computed and [`write_settlement`] writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSettlement {
    pub allocations: Vec<PendingAllocation>,
    /// The money account, the signed amount in its currency (positive in, negative out) and the
    /// same amount in the base currency. `None` when no money moves, as in a return that only
    /// reduces what is owed ([`plan_reduction`]).
    pub movement: Option<(Uuid, i64, i64)>,
    /// The open items as they stand after the allocations.
    pub items: Vec<OpenItem>,
}

/// Plans paying (payables) or collecting (receivables) `items`, each `(item, amount)` with
/// `amount` in the item's currency, with `account_amount` of `account`'s currency, and adds the
/// payment or collection lines of the posting rules to `entry`, one group per allocation.
///
/// Currency rules: every item is in one document currency `D`; the account currency `A` is `D`
/// or the base currency. With `A == D`, `account_amount` equals the allocated sum and is worth
/// `account_amount` converted at `rate` (required when `D` is foreign, refused otherwise). With
/// `A == base != D`, it is worth `account_amount` itself and `rate` is refused. That base value is
/// split over the allocations with [`split_paid`]; each allocation clears its share of the
/// carrying value and the pending VAT with [`settle`], and the difference between what was paid
/// and what was carried is a realized exchange gain or loss.
pub fn plan_settlement(
    entry: &mut EntryBuilder,
    base: Currency,
    kind: OpenItemKind,
    account: &MoneyAccount,
    account_amount: i64,
    rate: Option<ExchangeRate>,
    items: &[(OpenItem, i64)],
) -> Result<PendingSettlement, ApiError> {
    let invalid = |message: &str| Err(ApiError::Validation(message.to_owned()));
    let Some((first, _)) = items.first() else {
        return invalid("at least one open item must be settled");
    };
    let document = first.currency;
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    if !items.iter().all(|(item, _)| seen.insert(item.id)) {
        return invalid("each open item may be allocated once");
    }
    if !account.active {
        return invalid("the money account is inactive");
    }
    if account_amount <= 0 {
        return invalid("the amount must be positive");
    }
    for (item, amount) in items {
        if item.kind != kind {
            return invalid(match kind {
                OpenItemKind::Receivable => "only receivables can be collected",
                OpenItemKind::Payable => "only payables can be paid",
            });
        }
        if item.currency != document {
            return invalid("all open items must be in the same currency");
        }
        if !item.active || item.outstanding <= 0 {
            return invalid("open item is not open");
        }
        if *amount <= 0 || *amount > item.outstanding {
            return invalid(
                "each allocated amount must be positive and at most what is outstanding",
            );
        }
    }
    let amounts: Vec<i64> = items.iter().map(|(_, amount)| *amount).collect();
    let allocated = checked_sum(amounts.iter().copied())?;

    let paid_base = if account.currency == document {
        if account_amount != allocated {
            return invalid("the amount must equal the sum of the allocations");
        }
        match (document == base, rate) {
            (true, None) => account_amount,
            (true, Some(_)) => {
                return invalid("rate must be left out when the currency is the base currency");
            }
            (false, None) => {
                return invalid("rate is required when the currency is not the base currency");
            }
            (false, Some(rate)) => convert(Money::new(account_amount, document), rate, base)?.minor,
        }
    } else if account.currency == base {
        if rate.is_some() {
            return invalid("rate must be left out when paying from a base-currency account");
        }
        account_amount
    } else {
        return invalid("the money account must be in the document currency or the base currency");
    };

    let shares = split_paid(paid_base, &amounts)?;
    let money = AccountRef::Money(account.id);
    let mut allocations = Vec::with_capacity(items.len());
    let mut updated = Vec::with_capacity(items.len());
    for ((item, amount), paid) in items.iter().zip(shares) {
        let settled = settle(
            OpenBalance {
                outstanding: item.outstanding,
                outstanding_base: item.outstanding_base,
                vat_pending_base: item.vat_pending_base,
            },
            *amount,
        )?;
        let carrying = settled.carrying_base;
        let vat = settled.vat_base;
        match kind {
            OpenItemKind::Receivable => {
                let gain = paid
                    .checked_sub(carrying)
                    .ok_or(gridflow_core::CoreError::Overflow)?;
                entry.add(money.clone(), None, paid).add(
                    system(SystemAccount::AccountsReceivable),
                    None,
                    negate(carrying)?,
                );
                add_fx(entry, gain)?;
                entry
                    .add(system(SystemAccount::VatOutputPending), None, vat)
                    .add(
                        system(SystemAccount::VatOutputCollected),
                        None,
                        negate(vat)?,
                    );
            }
            OpenItemKind::Payable => {
                let gain = carrying
                    .checked_sub(paid)
                    .ok_or(gridflow_core::CoreError::Overflow)?;
                entry.add(money.clone(), None, negate(paid)?).add(
                    system(SystemAccount::AccountsPayable),
                    None,
                    carrying,
                );
                add_fx(entry, gain)?;
                entry
                    .add(system(SystemAccount::VatInputPending), None, negate(vat)?)
                    .add(system(SystemAccount::VatInputPaid), None, vat);
            }
        }
        allocations.push(PendingAllocation {
            open_item_id: item.id,
            amount: *amount,
            carrying_base: carrying,
            paid_base: paid,
            vat_base: vat,
        });
        updated.push(OpenItem {
            outstanding: settled.after.outstanding,
            outstanding_base: settled.after.outstanding_base,
            vat_pending_base: settled.after.vat_pending_base,
            ..item.clone()
        });
    }
    let movement = match kind {
        OpenItemKind::Receivable => (account.id, account_amount, paid_base),
        OpenItemKind::Payable => (account.id, -account_amount, negate(paid_base)?),
    };
    let movement = Some(movement);
    Ok(PendingSettlement {
        allocations,
        movement,
        items: updated,
    })
}

/// Plans a return or a discount against a document: `amount_doc` (in the document currency) worth
/// `amount_base`, of which `vat_base` is VAT, comes off `item`, the document's own open item read
/// with [`StoreTx::lock_open_items`](gridflow_store::StoreTx::lock_open_items), and adds the
/// lines of the posting rules to `entry`. The caller posts the other side (revenue, inventory,
/// cost) and writes the result with [`write_settlement`].
///
/// First the item is reduced by up to what it still owes ([`settle`] with `paid_base =
/// carrying_base`, so there is no exchange difference): Accounts receivable is credited (payable:
/// debited) with the carrying value and the reduced part's VAT comes off the pending VAT account.
/// Whatever exceeds what is outstanding is refunded to the customer (receivable: money out) or by
/// the supplier (payable: money in) through `refund`, a money account that must be active and in
/// the document currency, with the document's rate: `422` if it is needed and missing, or given
/// and inactive or in another currency, even when nothing is refunded. The
/// refund's base value is what is left of `amount_base` after the carrying value, so the entry
/// balances to the cent: the per-line base values the caller summed are at the document's rate,
/// and no total is converted on its own. When nothing is refunded, the cents by which
/// `amount_base` and the carrying value differ in a foreign currency (rounding only) are an
/// exchange gain or loss. The refund's VAT, `vat_base` minus the reduced part's, comes off
/// the collected (receivable) or paid (payable) VAT account, with its sign.
pub fn plan_reduction(
    entry: &mut EntryBuilder,
    item: &OpenItem,
    amount_doc: i64,
    amount_base: i64,
    vat_base: i64,
    refund: Option<(&MoneyAccount, Option<ExchangeRate>)>,
) -> Result<PendingSettlement, ApiError> {
    if amount_doc <= 0 || amount_base < 0 {
        return Err(ApiError::Backend(
            "plan_reduction: the amount must be positive".into(),
        ));
    }
    if !item.active {
        return Err(ApiError::Backend(
            "plan_reduction: the open item does not count".into(),
        ));
    }
    if let Some((account, _)) = refund {
        if !account.active {
            return invalid("the refund account is inactive");
        }
        if account.currency != item.currency {
            return invalid("the refund account must be in the document currency");
        }
    }
    let reduced = amount_doc.min(item.outstanding);
    let mut allocations = Vec::new();
    let mut items = Vec::new();
    let (carrying, vat_reduced) = if reduced > 0 {
        let settled = settle(
            OpenBalance {
                outstanding: item.outstanding,
                outstanding_base: item.outstanding_base,
                vat_pending_base: item.vat_pending_base,
            },
            reduced,
        )?;
        allocations.push(PendingAllocation {
            open_item_id: item.id,
            amount: reduced,
            carrying_base: settled.carrying_base,
            paid_base: settled.carrying_base,
            vat_base: settled.vat_base,
        });
        items.push(OpenItem {
            outstanding: settled.after.outstanding,
            outstanding_base: settled.after.outstanding_base,
            vat_pending_base: settled.after.vat_pending_base,
            ..item.clone()
        });
        (settled.carrying_base, settled.vat_base)
    } else {
        (0, 0)
    };
    let refund_doc = amount_doc - reduced;
    let refund_base = amount_base
        .checked_sub(carrying)
        .ok_or(gridflow_core::CoreError::Overflow)?;
    let vat_refund = vat_base
        .checked_sub(vat_reduced)
        .ok_or(gridflow_core::CoreError::Overflow)?;
    let movement = if refund_doc > 0 {
        let Some((account, rate)) = refund else {
            return invalid(
                "refund_account_id is required when the amount exceeds what is still owed",
            );
        };
        if rate.is_none() && refund_base != refund_doc {
            return Err(ApiError::Backend(
                "plan_reduction: a base-currency refund whose base value differs".into(),
            ));
        }
        Some(match item.kind {
            OpenItemKind::Receivable => (account.id, negate(refund_doc)?, negate(refund_base)?),
            OpenItemKind::Payable => (account.id, refund_doc, refund_base),
        })
    } else {
        None
    };
    let refund_money = movement.map(|(account_id, _, base)| (account_id, base));
    match item.kind {
        OpenItemKind::Receivable => {
            entry
                .add(
                    system(SystemAccount::AccountsReceivable),
                    None,
                    negate(carrying)?,
                )
                .add(system(SystemAccount::VatOutputPending), None, vat_reduced)
                .add(system(SystemAccount::VatOutputCollected), None, vat_refund);
        }
        OpenItemKind::Payable => {
            entry
                .add(system(SystemAccount::AccountsPayable), None, carrying)
                .add(
                    system(SystemAccount::VatInputPending),
                    None,
                    negate(vat_reduced)?,
                )
                .add(
                    system(SystemAccount::VatInputPaid),
                    None,
                    negate(vat_refund)?,
                );
        }
    }
    match refund_money {
        Some((account_id, base)) => {
            entry.add(AccountRef::Money(account_id), None, base);
        }
        // Nothing is refunded, so `refund_base` is only the rounding between the lines' base
        // values and the carrying value taken off the item: an exchange difference.
        None => match item.kind {
            OpenItemKind::Receivable => add_fx(entry, refund_base)?,
            OpenItemKind::Payable => add_fx(entry, negate(refund_base)?)?,
        },
    }
    Ok(PendingSettlement {
        allocations,
        movement,
        items,
    })
}

/// Writes what [`plan_settlement`] computed for operation `op_id`, after
/// [`PostingContext::record`] and after any new open item it settles has been inserted.
pub async fn write_settlement(
    ctx: &mut PostingContext,
    op_id: Uuid,
    pending: PendingSettlement,
) -> Result<(), ApiError> {
    for item in &pending.items {
        ctx.tx
            .update_open_item(
                item.id,
                item.outstanding,
                item.outstanding_base,
                item.vat_pending_base,
                item.active,
            )
            .await?;
    }
    let rows: Vec<SettlementRow> = pending
        .allocations
        .into_iter()
        .map(|allocation| SettlementRow {
            id: Uuid::now_v7(),
            operation_id: op_id,
            open_item_id: allocation.open_item_id,
            amount: allocation.amount,
            carrying_base: allocation.carrying_base,
            paid_base: allocation.paid_base,
            vat_base: allocation.vat_base,
        })
        .collect();
    if !rows.is_empty() {
        ctx.tx.insert_settlements(&rows).await?;
    }
    if let Some((account_id, amount, amount_base)) = pending.movement {
        ctx.write_money_movements(&[MoneyMovement {
            id: Uuid::now_v7(),
            operation_id: op_id,
            account_id,
            amount,
            amount_base,
        }])
        .await?;
    }
    Ok(())
}

fn system(account: SystemAccount) -> AccountRef {
    AccountRef::System(account)
}

fn negate(amount: i64) -> Result<i64, ApiError> {
    Ok(amount
        .checked_neg()
        .ok_or(gridflow_core::CoreError::Overflow)?)
}

/// A positive `gain` credits FxGain; a negative one is a loss and debits FxLoss.
fn add_fx(entry: &mut EntryBuilder, gain: i64) -> Result<(), ApiError> {
    if gain > 0 {
        entry.add(system(SystemAccount::FxGain), None, negate(gain)?);
    } else {
        entry.add(system(SystemAccount::FxLoss), None, negate(gain)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use gridflow_store::MoneyAccountKind;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    fn account(code: &str) -> MoneyAccount {
        MoneyAccount {
            id: Uuid::from_u128(9),
            name: "Bank".into(),
            kind: MoneyAccountKind::Bank,
            currency: currency(code),
            active: true,
        }
    }

    fn payable(id: u128, code: &str, outstanding: i64, base: i64, vat: i64) -> OpenItem {
        OpenItem {
            id: Uuid::from_u128(id),
            operation_id: Uuid::from_u128(1),
            kind: OpenItemKind::Payable,
            contact_id: None,
            currency: currency(code),
            due_date: None,
            original: outstanding,
            outstanding,
            outstanding_base: base,
            vat_pending_base: vat,
            active: true,
        }
    }

    fn entry() -> EntryBuilder {
        EntryBuilder::new(NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(), "")
    }

    fn net(entry: EntryBuilder, account: SystemAccount) -> i64 {
        entry
            .build()
            .unwrap()
            .lines
            .iter()
            .filter(|line| line.account == system(account))
            .map(|line| line.debit - line.credit)
            .sum()
    }

    #[test]
    fn a_base_currency_account_pays_a_foreign_item_and_books_the_difference() {
        let mut builder = entry();
        let item = payable(2, "USD", 11_600, 203_000, 28_000);
        let pending = plan_settlement(
            &mut builder,
            currency("MXN"),
            OpenItemKind::Payable,
            &account("MXN"),
            205_000,
            None,
            &[(item, 11_600)],
        )
        .unwrap();
        assert_eq!(
            pending.movement,
            Some((Uuid::from_u128(9), -205_000, -205_000))
        );
        assert_eq!(pending.items[0].outstanding, 0);
        assert_eq!(pending.items[0].outstanding_base, 0);
        assert_eq!(pending.allocations[0].paid_base, 205_000);
        assert_eq!(net(builder.clone(), SystemAccount::FxLoss), 2_000);
        assert_eq!(net(builder.clone(), SystemAccount::VatInputPaid), 28_000);
        assert_eq!(net(builder, SystemAccount::AccountsPayable), 203_000);
    }

    #[test]
    fn a_foreign_account_converts_at_the_rate_and_splits_over_items() {
        let mut builder = entry();
        let rate = ExchangeRate::parse("18").unwrap();
        let items = [
            (payable(2, "USD", 1_000, 17_000, 0), 500),
            (payable(3, "USD", 1_000, 17_000, 0), 1_000),
        ];
        let pending = plan_settlement(
            &mut builder,
            currency("MXN"),
            OpenItemKind::Payable,
            &account("USD"),
            1_500,
            Some(rate),
            &items,
        )
        .unwrap();
        let paid: Vec<i64> = pending.allocations.iter().map(|a| a.paid_base).collect();
        assert_eq!(paid, vec![9_000, 18_000]);
        let carrying: Vec<i64> = pending
            .allocations
            .iter()
            .map(|a| a.carrying_base)
            .collect();
        assert_eq!(carrying, vec![8_500, 17_000]);
        assert_eq!(pending.items[0].outstanding, 500);
        assert_eq!(net(builder, SystemAccount::FxLoss), 1_500);
    }

    #[test]
    fn currency_and_amount_rules_are_enforced() {
        let base = currency("MXN");
        let usd_item = || [(payable(2, "USD", 1_000, 17_000, 0), 1_000)];
        let rate = Some(ExchangeRate::parse("17").unwrap());
        type Case = (
            MoneyAccount,
            i64,
            Option<ExchangeRate>,
            Vec<(OpenItem, i64)>,
        );
        let cases: [Case; 8] = [
            (account("USD"), 1_000, None, usd_item().to_vec()),
            (account("USD"), 999, rate, usd_item().to_vec()),
            (account("MXN"), 17_000, rate, usd_item().to_vec()),
            (account("EUR"), 1_000, rate, usd_item().to_vec()),
            (account("MXN"), 0, None, usd_item().to_vec()),
            (
                account("USD"),
                1_001,
                rate,
                vec![(payable(2, "USD", 1_000, 1, 0), 1_001)],
            ),
            (
                account("MXN"),
                100,
                rate,
                vec![(payable(2, "MXN", 100, 100, 0), 100)],
            ),
            (account("USD"), 1_000, rate, Vec::new()),
        ];
        for (account, amount, rate, items) in cases {
            let result = plan_settlement(
                &mut entry(),
                base,
                OpenItemKind::Payable,
                &account,
                amount,
                rate,
                &items,
            );
            assert!(matches!(result, Err(ApiError::Validation(_))), "{amount}");
        }
        let receivable = OpenItem {
            kind: OpenItemKind::Receivable,
            ..payable(2, "MXN", 100, 100, 0)
        };
        let result = plan_settlement(
            &mut entry(),
            base,
            OpenItemKind::Payable,
            &account("MXN"),
            100,
            None,
            &[(receivable, 100)],
        );
        assert!(matches!(result, Err(ApiError::Validation(_))));
    }

    fn receivable(outstanding: i64, base: i64, vat: i64) -> OpenItem {
        OpenItem {
            kind: OpenItemKind::Receivable,
            ..payable(2, "USD", outstanding, base, vat)
        }
    }

    #[test]
    fn a_reduction_beyond_what_is_owed_refunds_the_rest() {
        let mut builder = entry();
        let rate = ExchangeRate::parse("17").unwrap();
        let usd = account("USD");
        let pending = plan_reduction(
            &mut builder,
            &receivable(1_160, 19_720, 2_720),
            2_320,
            39_440,
            5_440,
            Some((&usd, Some(rate))),
        )
        .unwrap();
        builder.add(system(SystemAccount::Revenue), None, 34_000);
        assert_eq!(pending.allocations[0].amount, 1_160);
        assert_eq!(pending.allocations[0].carrying_base, 19_720);
        assert_eq!(pending.allocations[0].paid_base, 19_720);
        assert_eq!(pending.items[0].outstanding, 0);
        assert_eq!(pending.items[0].vat_pending_base, 0);
        assert_eq!(pending.movement, Some((usd.id, -1_160, -19_720)));
        assert_eq!(
            net(builder.clone(), SystemAccount::AccountsReceivable),
            -19_720
        );
        assert_eq!(net(builder.clone(), SystemAccount::VatOutputPending), 2_720);
        assert_eq!(net(builder, SystemAccount::VatOutputCollected), 2_720);
    }

    #[test]
    fn a_reduction_books_the_rounding_against_the_carrying_value_as_exchange() {
        let mut builder = entry();
        let pending = plan_reduction(
            &mut builder,
            &receivable(300, 5_000, 0),
            100,
            1_667,
            0,
            None,
        )
        .unwrap();
        assert_eq!(pending.allocations[0].carrying_base, 1_667);
        assert_eq!(pending.movement, None);
        let mut builder = entry();
        plan_reduction(
            &mut builder,
            &receivable(300, 5_000, 0),
            100,
            1_666,
            0,
            None,
        )
        .unwrap();
        builder.add(system(SystemAccount::Revenue), None, 1_666);
        assert_eq!(net(builder.clone(), SystemAccount::FxLoss), 1);
        assert_eq!(net(builder, SystemAccount::AccountsReceivable), -1_667);
    }

    #[test]
    fn a_refund_needs_an_account_in_the_document_currency() {
        let item = receivable(0, 0, 0);
        let mxn = account("MXN");
        for refund in [None, Some((&mxn, None))] {
            let result = plan_reduction(&mut entry(), &item, 100, 1_700, 0, refund);
            assert!(matches!(result, Err(ApiError::Validation(_))));
        }
        let owing = receivable(1_000, 17_000, 0);
        let result = plan_reduction(&mut entry(), &owing, 100, 1_700, 0, Some((&mxn, None)));
        assert!(
            matches!(result, Err(ApiError::Validation(_))),
            "checked even when nothing is refunded"
        );
    }

    #[test]
    fn an_open_item_cannot_be_allocated_twice() {
        let item = payable(2, "MXN", 1_000, 1_000, 0);
        let mut builder = entry();
        let result = plan_settlement(
            &mut builder,
            currency("MXN"),
            OpenItemKind::Payable,
            &account("MXN"),
            1_000,
            None,
            &[(item.clone(), 500), (item, 500)],
        );
        match result {
            Err(ApiError::Validation(message)) => {
                assert_eq!(message, "each open item may be allocated once");
            }
            other => panic!("{other:?}"),
        }
        assert!(builder.build().is_err(), "nothing was added to the entry");
    }
}
