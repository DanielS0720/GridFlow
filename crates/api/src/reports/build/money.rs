//! Money account balances and movements over a range, from one report snapshot.

use std::collections::HashMap;

use chrono::NaiveDate;
use gridflow_core::{CoreError, DateRange};
use gridflow_store::{MoneyMovementRow, ReportReader};
use uuid::Uuid;

use super::income::data_error;
use crate::error::ApiError;

/// The most movements one money accounts report lists, over all its accounts.
pub const MOVEMENT_LIMIT: u32 = 1_000;

/// One money account over a range. Amounts are in minor units of the account's currency except
/// `closing_base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountFigures {
    pub id: Uuid,
    /// The balance at the end of the day before the range.
    pub opening: i64,
    pub inflows: i64,
    pub outflows: i64,
    /// The balance at the end of the range: always `opening + inflows − outflows`.
    pub closing: i64,
    /// The closing balance in the base currency.
    pub closing_base: i64,
    /// The account's movements among those the report lists.
    pub movements: Vec<MoneyMovementRow>,
}

/// The money accounts report's figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyAccounts {
    /// Every money account, oldest first.
    pub accounts: Vec<AccountFigures>,
    /// Whether movements of the range were left out of the lists.
    pub truncated: bool,
}

/// Every money account over `range` cut at `as_of` (the point-in-time rule: a period that ends
/// after `as_of` is read up to `as_of`), all from one snapshot. With `cut` the earlier of
/// `range.to` and `as_of`:
///
/// - `opening` from [`ReportReader::money_balances_at`] on the day before `range.from`;
/// - `closing` and `closing_base` from [`ReportReader::money_balances_at`] on `cut`;
/// - `inflows` and `outflows` from [`ReportReader::money_flows_in`] over `range.from..=cut`;
/// - `movements` from [`ReportReader::money_movements_in`] over the same days with `limit`, for
///   display only.
///
/// A period that starts after `as_of` has not begun: every account shows its balance at `as_of`
/// as both opening and closing, with no flows or movements.
///
/// So `opening + inflows − outflows = closing` however many movements are left out; a
/// figure that breaks it means the books are inconsistent and is a server fault.
pub async fn money_accounts(
    reader: &mut dyn ReportReader,
    range: DateRange,
    as_of: NaiveDate,
    limit: u32,
) -> Result<MoneyAccounts, ApiError> {
    let Ok(range) = DateRange::new(range.from, range.to.min(as_of)) else {
        return not_begun(reader, as_of).await;
    };
    let before = range.from.pred_opt().ok_or_else(|| {
        ApiError::Validation("the period starts on the first representable day".to_owned())
    })?;
    let opening: HashMap<Uuid, i64> = reader
        .money_balances_at(before)
        .await?
        .into_iter()
        .map(|(id, amount, _)| (id, amount))
        .collect();
    let closing = reader.money_balances_at(range.to).await?;
    let flows: HashMap<Uuid, (i64, i64)> = reader
        .money_flows_in(range)
        .await?
        .into_iter()
        .map(|(id, inflow, outflow)| (id, (inflow, outflow)))
        .collect();
    let (movements, truncated) = reader.money_movements_in(range, limit).await?;
    let mut by_account: HashMap<Uuid, Vec<MoneyMovementRow>> = HashMap::new();
    for movement in movements {
        by_account
            .entry(movement.account_id)
            .or_default()
            .push(movement);
    }
    let mut accounts = Vec::with_capacity(closing.len());
    for (id, closing, closing_base) in closing {
        let opening = opening.get(&id).copied().unwrap_or(0);
        let (inflows, outflows) = flows.get(&id).copied().unwrap_or((0, 0));
        let expected = opening
            .checked_add(inflows)
            .and_then(|sum| sum.checked_sub(outflows))
            .ok_or_else(|| data_error("money account flows", CoreError::Overflow))?;
        if expected != closing {
            return Err(ApiError::Backend(format!(
                "money account {id}: opening {opening} + inflows {inflows} - outflows {outflows} \
                 is not the closing balance {closing}"
            )));
        }
        accounts.push(AccountFigures {
            id,
            opening,
            inflows,
            outflows,
            closing,
            closing_base,
            movements: by_account.remove(&id).unwrap_or_default(),
        });
    }
    Ok(MoneyAccounts {
        accounts,
        truncated,
    })
}

/// Every money account of a period that starts after `as_of`: its balance at `as_of`, unchanged.
async fn not_begun(
    reader: &mut dyn ReportReader,
    as_of: NaiveDate,
) -> Result<MoneyAccounts, ApiError> {
    let accounts = reader
        .money_balances_at(as_of)
        .await?
        .into_iter()
        .map(|(id, closing, closing_base)| AccountFigures {
            id,
            opening: closing,
            inflows: 0,
            outflows: 0,
            closing,
            closing_base,
            movements: Vec::new(),
        })
        .collect();
    Ok(MoneyAccounts {
        accounts,
        truncated: false,
    })
}
