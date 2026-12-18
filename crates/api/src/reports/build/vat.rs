//! VAT on a cash basis (spec §7.3, LIVA): VAT counts when it is collected or paid, so the report
//! reads the collected and paid VAT accounts of the range, month by month, and what is still
//! pending at its end (or today, when it ends later).

use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, CoreError, DateRange, SystemAccount};
use gridflow_store::ReportReader;

use super::income::data_error;
use crate::error::ApiError;

/// Whether the net VAT of a range is owed to the tax authority or in the business's favour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetStatus {
    /// More VAT collected than paid: `net > 0`.
    Payable,
    /// More VAT paid than collected: `net < 0`.
    InFavour,
    /// `net == 0`.
    Zero,
}

impl NetStatus {
    pub fn of(net: i64) -> NetStatus {
        match net.cmp(&0) {
            std::cmp::Ordering::Greater => NetStatus::Payable,
            std::cmp::Ordering::Less => NetStatus::InFavour,
            std::cmp::Ordering::Equal => NetStatus::Zero,
        }
    }

    /// The stable key. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            NetStatus::Payable => "payable",
            NetStatus::InFavour => "in_favour",
            NetStatus::Zero => "zero",
        }
    }
}

/// The VAT that moved in a range, in minor units of the base currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VatFlow {
    /// Credits less debits of VAT output collected.
    pub output_collected: i64,
    /// Debits less credits of VAT input paid.
    pub input_paid: i64,
    /// `output_collected - input_paid`.
    pub net: i64,
}

/// The VAT flow of the ledger totals of a range.
pub fn flow(totals: &[AccountTotal]) -> Result<VatFlow, ApiError> {
    let overflow = || data_error("vat report", CoreError::Overflow);
    let mut output_collected = 0i64;
    let mut input_paid = 0i64;
    for total in totals {
        let (target, side) = match total.account {
            AccountRef::System(SystemAccount::VatOutputCollected) => {
                (&mut output_collected, total.credit.checked_sub(total.debit))
            }
            AccountRef::System(SystemAccount::VatInputPaid) => {
                (&mut input_paid, total.debit.checked_sub(total.credit))
            }
            _ => continue,
        };
        *target = side
            .and_then(|amount| target.checked_add(amount))
            .ok_or_else(overflow)?;
    }
    let net = output_collected
        .checked_sub(input_paid)
        .ok_or_else(overflow)?;
    Ok(VatFlow {
        output_collected,
        input_paid,
        net,
    })
}

/// The VAT flow of `range`, from one snapshot.
pub async fn vat_flow(
    reader: &mut dyn ReportReader,
    range: DateRange,
) -> Result<VatFlow, ApiError> {
    flow(&reader.account_totals(range).await?)
}

/// The VAT report of a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VatSummary {
    pub total: VatFlow,
    /// One per calendar month of the range, clipped to it.
    pub months: Vec<(DateRange, VatFlow)>,
    /// The VAT of sales not collected yet at `as_of`: minus the balance of VAT output pending.
    pub output_pending: i64,
    /// The VAT of purchases and expenses not paid yet at `as_of`: the balance of VAT input
    /// pending.
    pub input_pending: i64,
}

/// The VAT report of `range`, from one snapshot. The pending balances are point-in-time values,
/// read at `as_of`: the range's end, or today when the range ends later.
pub async fn vat(
    reader: &mut dyn ReportReader,
    range: DateRange,
    as_of: NaiveDate,
) -> Result<VatSummary, ApiError> {
    let total = vat_flow(reader, range).await?;
    let mut months = Vec::new();
    for month in range.months() {
        months.push((month, vat_flow(reader, month).await?));
    }
    let output_pending = reader
        .account_balance(&AccountRef::System(SystemAccount::VatOutputPending), as_of)
        .await?
        .checked_neg()
        .ok_or_else(|| data_error("vat output pending", CoreError::Overflow))?;
    let input_pending = reader
        .account_balance(&AccountRef::System(SystemAccount::VatInputPending), as_of)
        .await?;
    Ok(VatSummary {
        total,
        months,
        output_pending,
        input_pending,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(account: SystemAccount, debit: i64, credit: i64) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: None,
            debit,
            credit,
        }
    }

    #[test]
    fn flow_reads_only_collected_and_paid_vat() {
        let totals = [
            total(SystemAccount::VatOutputCollected, 500, 8_500),
            total(SystemAccount::VatInputPaid, 1_800, 200),
            total(SystemAccount::VatOutputPending, 0, 16_000),
            total(SystemAccount::VatInputPending, 3_000, 0),
            total(SystemAccount::Revenue, 0, 100_000),
        ];
        assert_eq!(
            flow(&totals).unwrap(),
            VatFlow {
                output_collected: 8_000,
                input_paid: 1_600,
                net: 6_400,
            }
        );
        assert_eq!(flow(&[]).unwrap(), VatFlow::default());
    }

    #[test]
    fn net_status() {
        assert_eq!(NetStatus::of(1), NetStatus::Payable);
        assert_eq!(NetStatus::of(-1), NetStatus::InFavour);
        assert_eq!(NetStatus::of(0), NetStatus::Zero);
        assert_eq!(NetStatus::InFavour.key(), "in_favour");
    }
}
