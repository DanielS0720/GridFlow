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
    MoneyAccount, MoneyMovement, OpenItem, OpenItemKind, OperationDetail, OperationKind,
    SettlementRow, Store,
};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::invalid;
use crate::ops::{PostingContext, checked_sum, parse_rate, referenced};
use crate::validate;

/// The most open items one collection or payment may settle.
pub const MAX_ALLOCATIONS: usize = 100;

/// A collection of receivables or a payment of payables, from one money account.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettlementRequest {
    /// After the last closed period and not before the opening balance.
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
    pub rate: Option<String>,
    /// Up to 500 characters.
    pub memo: Option<String>,
    /// 1 to 100 open items, each at most once.
    pub allocations: Vec<AllocationRequest>,
}

/// How much of one open item a collection or payment settles.
#[derive(Debug, Deserialize, ToSchema)]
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
/// plan → record → settlements, money movement and open items → commit.
pub async fn collection(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: SettlementRequest,
) -> Result<OperationDetail, ApiError> {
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
) -> Result<OperationDetail, ApiError> {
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
) -> Result<OperationDetail, ApiError> {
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
    ctx.commit(op.id).await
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
    /// same amount in the base currency.
    pub movement: (Uuid, i64, i64),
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
    Ok(PendingSettlement {
        allocations,
        movement,
        items: updated,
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
    ctx.tx.insert_settlements(&rows).await?;
    let (account_id, amount, amount_base) = pending.movement;
    ctx.tx
        .insert_money_movements(&[MoneyMovement {
            id: Uuid::now_v7(),
            operation_id: op_id,
            account_id,
            amount,
            amount_base,
        }])
        .await?;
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
        assert_eq!(pending.movement.1, -205_000);
        assert_eq!(pending.movement.2, -205_000);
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
