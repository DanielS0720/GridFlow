//! Money that changes hands without touching the income statement: transfers between money
//! accounts and the owner's contributions and withdrawals (spec §7.8).
//!
//! None of them has lines, open items or settlements: the entry and the money movements are the
//! whole record. A transfer moves one base-currency value `B` from one money account to the other,
//! so it never posts an exchange gain or loss. A base-currency account always holds the same
//! amount in its own currency and in the base currency, so `B` is what the base-currency side of a
//! transfer says it is: `amount_sent` from a base-currency account, `amount_received` into one.

use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, Currency, EntryBuilder, ExchangeRate, Money, SystemAccount, convert,
};
use gridflow_store::{MoneyAccount, MoneyMovement, OperationKind, Store};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::invalid;
use crate::ops::fx_check::{implied_rate, rate_warning};
use crate::ops::{Posted, PostingContext, Warning, parse_rate, referenced};
use crate::validate;

/// Money moved from one money account to another.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The active money account the money leaves.
    pub from_account_id: Uuid,
    /// The active money account the money enters. It must not be the same account.
    pub to_account_id: Uuid,
    /// What leaves `from_account_id`, in minor units of its currency; greater than zero.
    #[schema(example = 100_000)]
    pub amount_sent: i64,
    /// What enters `to_account_id`, in minor units of its currency; greater than zero. Required
    /// when the two accounts are in different currencies, refused when they share one (then the
    /// amount received is `amount_sent`).
    #[schema(example = 1_750_000)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_received: Option<i64>,
    /// The exchange rate of `from_account_id`'s currency to the base currency, a decimal string
    /// with up to 6 decimals. Required only when both accounts are in foreign currencies, where
    /// the base value of the transfer is `amount_sent` converted with it. Refused when either
    /// account is in the base currency: the base value is then `amount_sent` (sending account in
    /// the base currency) or `amount_received` (receiving account in the base currency).
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

/// Money the owner puts into a money account or takes out of it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OwnerMovementRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The active money account the money goes into or comes out of.
    pub money_account_id: Uuid,
    /// In minor units of the money account's currency; greater than zero.
    #[schema(example = 500_000)]
    pub amount: i64,
    /// The exchange rate of the money account's currency to the base currency, a decimal string
    /// with up to 6 decimals. Required when the account is in a foreign currency, refused when it
    /// is in the base currency.
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

/// Transfers between two money accounts: validate → begin → read both accounts → compute the
/// base value → record → money movements → commit.
///
/// The base value `B` is `amount_sent` when the sending account is in the base currency,
/// `amount_received` when only the receiving account is, and `amount_sent` converted with the
/// required `rate` when neither is. The operation's currency is the sending account's and its
/// rate is the request's, so it has none when either account is in the base currency. The entry
/// debits the receiving account and credits the sending one for `B`; the receiving account's
/// movement records `amount_received` in its own currency with base value `B`.
pub async fn transfer(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: TransferRequest,
) -> Result<Posted, ApiError> {
    positive(request.amount_sent, "amount_sent")?;
    if let Some(received) = request.amount_received {
        positive(received, "amount_received")?;
    }
    if request.from_account_id == request.to_account_id {
        return invalid("from_account_id and to_account_id must be different accounts");
    }
    let memo = validate::memo(request.memo.as_deref())?;
    let rate = request.rate.as_deref().map(parse_rate).transpose()?;

    let mut ctx = PostingContext::begin(store, user_id).await?;
    ctx.check_date(request.date)?;
    let from = active_account(&mut ctx, request.from_account_id, "from_account_id").await?;
    let to = active_account(&mut ctx, request.to_account_id, "to_account_id").await?;
    let received = if from.currency == to.currency {
        if request.amount_received.is_some() {
            return invalid("amount_received must be left out when both accounts share a currency");
        }
        request.amount_sent
    } else {
        request.amount_received.ok_or_else(|| {
            ApiError::Validation(
                "amount_received is required when the accounts are in different currencies".into(),
            )
        })?
    };
    let value = transfer_value(
        ctx.base(),
        (from.currency, request.amount_sent),
        (to.currency, received),
        rate,
    )?;
    let warning = rate_check(
        &mut ctx,
        request.date,
        (from.currency, request.amount_sent),
        (to.currency, received),
        value,
        rate,
    )
    .await?;
    if let Some(warning) = warning {
        ctx.warn(warning);
    }

    let mut entry = EntryBuilder::new(request.date, memo.clone());
    entry
        .add(AccountRef::Money(to.id), None, value)
        .add(AccountRef::Money(from.id), None, -value);
    let mut op = ctx.new_operation(
        OperationKind::Transfer,
        request.date,
        None,
        from.currency,
        rate,
        memo,
    );
    ctx.record(&mut op, &[], entry).await?;
    ctx.write_money_movements(&[
        movement(op.id, from.id, -request.amount_sent, -value),
        movement(op.id, to.id, received, value),
    ])
    .await?;
    ctx.finish(op.id).await
}

/// The `rate_deviation` warning of a transfer between accounts in different currencies, if it
/// has one, from `(currency, amount)` of each side and the base value `value`.
///
/// The rate checked is that of the foreign currency when one side is the base currency, implied by
/// the amount of that currency against the base value, and the request's `rate`, the sending
/// currency's, when both are foreign. A transfer has no document, so the only reference is the
/// last rate recorded for the currency. It must run before [`PostingContext::record`], so that
/// the transfer is not its own reference.
async fn rate_check(
    ctx: &mut PostingContext,
    date: NaiveDate,
    (from, sent): (Currency, i64),
    (to, received): (Currency, i64),
    value: i64,
    rate: Option<ExchangeRate>,
) -> Result<Option<Warning>, ApiError> {
    let base = ctx.base();
    let (currency, checked) = if from == to {
        return Ok(None);
    } else if from == base {
        (to, implied_rate(value, base, received, to)?)
    } else if to == base {
        (from, implied_rate(value, base, sent, from)?)
    } else if let Some(rate) = rate {
        (from, rate)
    } else {
        return Ok(None);
    };
    rate_warning(ctx, currency, date, checked, None).await
}

/// The owner puts money into a money account: debits the account and credits Owner equity.
pub async fn owner_contribution(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: OwnerMovementRequest,
) -> Result<Posted, ApiError> {
    owner_movement(store, user_id, OperationKind::OwnerContribution, 1, request).await
}

/// The owner takes money out of a money account: credits the account and debits Owner equity.
pub async fn owner_withdrawal(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    request: OwnerMovementRequest,
) -> Result<Posted, ApiError> {
    owner_movement(store, user_id, OperationKind::OwnerWithdrawal, -1, request).await
}

/// `direction` is `1` when money enters the account and `-1` when it leaves. The operation's
/// currency is the money account's and its rate is the request's.
async fn owner_movement(
    store: &Arc<dyn Store>,
    user_id: Uuid,
    kind: OperationKind,
    direction: i64,
    request: OwnerMovementRequest,
) -> Result<Posted, ApiError> {
    positive(request.amount, "amount")?;
    let memo = validate::memo(request.memo.as_deref())?;
    let rate = request.rate.as_deref().map(parse_rate).transpose()?;

    let mut ctx = PostingContext::begin(store, user_id).await?;
    ctx.check_date(request.date)?;
    let account = active_account(&mut ctx, request.money_account_id, "money_account_id").await?;
    let value = base_value(ctx.base(), account.currency, request.amount, rate)?;

    let mut entry = EntryBuilder::new(request.date, memo.clone());
    entry
        .add(AccountRef::Money(account.id), None, direction * value)
        .add(
            AccountRef::System(SystemAccount::OwnerEquity),
            None,
            -direction * value,
        );
    let mut op = ctx.new_operation(kind, request.date, None, account.currency, rate, memo);
    ctx.record(&mut op, &[], entry).await?;
    ctx.write_money_movements(&[movement(
        op.id,
        account.id,
        direction * request.amount,
        direction * value,
    )])
    .await?;
    ctx.finish(op.id).await
}

fn positive(amount: i64, field: &str) -> Result<(), ApiError> {
    if amount > 0 {
        Ok(())
    } else {
        invalid(&format!("{field} must be greater than zero"))
    }
}

/// A money account the request names: it must exist and be active.
async fn active_account(
    ctx: &mut PostingContext,
    id: Uuid,
    field: &str,
) -> Result<MoneyAccount, ApiError> {
    let account = referenced(ctx.tx.money_account(id).await, field)?;
    if account.active {
        Ok(account)
    } else {
        invalid(&format!("{field} must be an active money account"))
    }
}

fn movement(operation_id: Uuid, account_id: Uuid, amount: i64, amount_base: i64) -> MoneyMovement {
    MoneyMovement {
        id: Uuid::now_v7(),
        operation_id,
        account_id,
        amount,
        amount_base,
    }
}

/// The base value `B` of a transfer, from `(currency, amount)` of each side. Into a base-currency
/// account from a foreign one it is what that account receives, and `rate` is refused; anywhere
/// else it is [`base_value`] of what is sent.
fn transfer_value(
    base: Currency,
    (from, sent): (Currency, i64),
    (to, received): (Currency, i64),
    rate: Option<ExchangeRate>,
) -> Result<i64, ApiError> {
    if from != base && to == base {
        if rate.is_some() {
            return invalid(
                "rate must be left out when the receiving account is in the base currency",
            );
        }
        return Ok(received);
    }
    base_value(base, from, sent, rate)
}

/// What `amount` of `currency` is worth in the base currency: itself in the base currency, where
/// `rate` must be left out, and converted with `rate`, which is then required, in any other
/// currency. It must come to at least one minor unit.
pub(crate) fn base_value(
    base: Currency,
    currency: Currency,
    amount: i64,
    rate: Option<ExchangeRate>,
) -> Result<i64, ApiError> {
    let value = match (currency == base, rate) {
        (true, None) => amount,
        (true, Some(_)) => {
            return invalid("rate must be left out when the money account is in the base currency");
        }
        (false, None) => {
            return invalid("rate is required when the money account is not in the base currency");
        }
        (false, Some(rate)) => convert(Money::new(amount, currency), rate, base)?.minor,
    };
    if value > 0 {
        Ok(value)
    } else {
        invalid("the amount is worth less than one minor unit of the base currency")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    fn message(result: Result<i64, ApiError>) -> String {
        match result {
            Err(ApiError::Validation(message)) => message,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_base_value_follows_the_currency_and_the_rate() {
        let (mxn, usd) = (currency("MXN"), currency("USD"));
        let rate = ExchangeRate::parse("17.5").unwrap();
        assert_eq!(base_value(mxn, mxn, 1_234, None).unwrap(), 1_234);
        assert_eq!(
            base_value(mxn, usd, 100_000, Some(rate)).unwrap(),
            1_750_000
        );
        assert_eq!(
            message(base_value(mxn, mxn, 1_234, Some(rate))),
            "rate must be left out when the money account is in the base currency"
        );
        assert_eq!(
            message(base_value(mxn, usd, 1_234, None)),
            "rate is required when the money account is not in the base currency"
        );
    }

    #[test]
    fn a_transfer_is_worth_what_its_base_currency_side_says() {
        let (mxn, usd, eur) = (currency("MXN"), currency("USD"), currency("EUR"));
        let rate = ExchangeRate::parse("17").unwrap();
        let value = |from, to, rate| transfer_value(mxn, from, to, rate);
        assert_eq!(value((mxn, 500), (mxn, 500), None).unwrap(), 500);
        assert_eq!(value((mxn, 500), (usd, 30), None).unwrap(), 500);
        assert_eq!(value((usd, 30), (mxn, 497), None).unwrap(), 497);
        assert_eq!(value((usd, 30), (eur, 25), Some(rate)).unwrap(), 510);
        assert_eq!(
            message(value((usd, 30), (mxn, 497), Some(rate))),
            "rate must be left out when the receiving account is in the base currency"
        );
        assert_eq!(
            message(value((mxn, 500), (usd, 30), Some(rate))),
            "rate must be left out when the money account is in the base currency"
        );
        assert_eq!(
            message(value((usd, 30), (eur, 25), None)),
            "rate is required when the money account is not in the base currency"
        );
    }

    #[test]
    fn an_amount_that_converts_to_nothing_is_refused() {
        let (mxn, usd) = (currency("MXN"), currency("USD"));
        let rate = ExchangeRate::parse("0.000001").unwrap();
        assert_eq!(
            message(base_value(mxn, usd, 1, Some(rate))),
            "the amount is worth less than one minor unit of the base currency"
        );
    }
}
