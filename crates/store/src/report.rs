//! Reads for reports (D4-A): each engine sums in SQL only what is easy to keep identical on
//! both, inside one read-only snapshot per report, and `gridflow-core` builds the statements.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, DateRange};
use uuid::Uuid;

use crate::{OperationKind, OperationLine, StoreError};

/// One operation line as a flow report counts it on `date`.
///
/// An operation counts with `sign = 1` on its own date and, once cancelled, with `sign = -1` on
/// the date of its cancellation, which is what the ledger does: a closed period never changes.
/// Why an inventory adjustment line moved stock is in `line.adjustment_kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportLine {
    pub date: NaiveDate,
    pub operation_id: Uuid,
    pub kind: OperationKind,
    /// `1` or `-1`.
    pub sign: i8,
    pub line: OperationLine,
}

/// A read-only snapshot of the books, from [`Store::read_snapshot`](crate::Store::read_snapshot).
///
/// Every read sees the same committed state, whatever is written meanwhile. Dropping the reader
/// ends the snapshot.
#[async_trait]
pub trait ReportReader: Send {
    /// For every (account, category) pair with journal lines dated in `range` (both ends
    /// included), the sum of their debits and the sum of their credits, in the order of
    /// [`sort_account_totals`]. Pairs without lines in the range are not
    /// listed. A sum that does not fit in an `i64` fails with [`StoreError::Backend`].
    async fn account_totals(&mut self, range: DateRange) -> Result<Vec<AccountTotal>, StoreError>;

    /// Total debit minus total credit of `account` over entries dated `<= up_to`, as
    /// [`Store::account_balance`](crate::Store::account_balance).
    async fn account_balance(
        &mut self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError>;

    /// The lines of the operations of `kinds`, once with `sign = 1` on the operation's date when
    /// it is in `range`, and once more with `sign = -1` on the date of its cancellation when that
    /// is in `range`. An operation cancelled on its own date therefore nets to zero. Ordered by
    /// date, operation id, line number and then sign (`1` first). No kinds, no lines.
    async fn report_lines(
        &mut self,
        range: DateRange,
        kinds: &[OperationKind],
    ) -> Result<Vec<ReportLine>, StoreError>;

    /// The income actually collected, without VAT, per day of `range` (RESICO's "ingresos
    /// efectivamente cobrados"), by date.
    ///
    /// A `sale` or `collection` operation brings in `paid_base - vat_base` of its settlements of
    /// `receivable` open items. A `customer_return` or `sale_discount` operation takes out the
    /// money it paid out in the base currency (minus its money movements' `amount_base`) less its
    /// debit to VAT output collected. Each operation counts on its own date and, with the
    /// opposite sign, on the date of its cancellation, as in [`ReportReader::report_lines`].
    /// Days whose total is zero are not listed.
    async fn cash_income(&mut self, range: DateRange) -> Result<Vec<(NaiveDate, i64)>, StoreError>;
}

/// The days in `range` on which an operation dated `from`, and cancelled on `until` if it was,
/// counts, each with its sign: `1` on its own date and `-1` on its cancellation's. Shared by the
/// engines so that both expand operation spans the same way.
pub fn counted_on(
    range: DateRange,
    from: NaiveDate,
    until: Option<NaiveDate>,
) -> impl Iterator<Item = (NaiveDate, i8)> {
    let within = move |day: &NaiveDate| range.from <= *day && *day <= range.to;
    std::iter::once((from, 1))
        .chain(until.map(|day| (day, -1)))
        .filter(move |(day, _)| within(day))
}

/// What one operation of [`ReportReader::cash_income`] adds to it, from the sums the engines
/// read: `paid` and `vat`, the `paid_base` and `vat_base` of its settlements of receivables;
/// `moved`, its money movements' `amount_base`; and `vat_debit`, its debit to VAT output
/// collected. A sale or a collection brings in `paid - vat`. A return or a discount takes out the
/// money it paid out (`-moved`) less the VAT it gave back: `moved + vat_debit`. Overflow, or any
/// other kind of operation, is [`StoreError::Backend`].
pub fn cash_income_of(
    kind: OperationKind,
    paid: i64,
    vat: i64,
    moved: i64,
    vat_debit: i64,
) -> Result<i64, StoreError> {
    let overflow = || StoreError::Backend("an operation's cash income overflows".to_owned());
    match kind {
        OperationKind::Sale | OperationKind::Collection => {
            paid.checked_sub(vat).ok_or_else(overflow)
        }
        OperationKind::CustomerReturn | OperationKind::SaleDiscount => {
            moved.checked_add(vat_debit).ok_or_else(overflow)
        }
        other => Err(StoreError::Backend(format!(
            "a {} operation has no cash income",
            other.key()
        ))),
    }
}

/// Puts account totals in the order [`ReportReader::account_totals`] promises: by account kind
/// (`money` before `system`), then account key, then category (no category first), all compared
/// byte by byte. Sorting here, not in SQL, keeps the order independent of database collations.
pub fn sort_account_totals(totals: &mut [AccountTotal]) {
    fn sort_key(total: &AccountTotal) -> (&'static str, String, Option<Uuid>) {
        match &total.account {
            AccountRef::Money(id) => ("money", id.hyphenated().to_string(), total.category_id),
            AccountRef::System(account) => ("system", account.key().to_owned(), total.category_id),
        }
    }
    totals.sort_by_cached_key(sort_key);
}

/// Puts report lines in the order [`ReportReader::report_lines`] promises.
pub fn sort_report_lines(lines: &mut [ReportLine]) {
    lines.sort_by_key(|row| {
        (
            row.date,
            row.operation_id,
            row.line.line_no,
            std::cmp::Reverse(row.sign),
        )
    });
}

/// Sums signed amounts per day, in date order, leaving out days that net to zero, as
/// [`ReportReader::cash_income`] promises. A total that does not fit in an `i64` fails with
/// [`StoreError::Backend`].
pub fn sum_by_day(
    amounts: impl IntoIterator<Item = (NaiveDate, i8, i64)>,
) -> Result<Vec<(NaiveDate, i64)>, StoreError> {
    let overflow = || StoreError::Backend("a daily cash income total overflows".to_owned());
    let mut days: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for (day, sign, amount) in amounts {
        let signed = amount.checked_mul(i64::from(sign)).ok_or_else(overflow)?;
        let total = days.entry(day).or_insert(0);
        *total = total.checked_add(signed).ok_or_else(overflow)?;
    }
    Ok(days.into_iter().filter(|(_, total)| *total != 0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, month, day).expect("a valid date")
    }

    fn january() -> DateRange {
        DateRange::new(day(1, 1), day(1, 31)).expect("a valid range")
    }

    #[test]
    fn operations_count_on_their_date_and_back_on_their_cancellation() {
        let counted = |from, until| counted_on(january(), from, until).collect::<Vec<_>>();
        assert_eq!(counted(day(1, 10), None), vec![(day(1, 10), 1)]);
        assert_eq!(
            counted(day(1, 10), Some(day(1, 31))),
            vec![(day(1, 10), 1), (day(1, 31), -1)]
        );
        assert_eq!(counted(day(1, 1), Some(day(2, 1))), vec![(day(1, 1), 1)]);
        let new_year_eve = NaiveDate::from_ymd_opt(2026, 12, 31).expect("a valid date");
        assert_eq!(
            counted(new_year_eve, Some(day(1, 1))),
            vec![(day(1, 1), -1)]
        );
        assert_eq!(counted(day(2, 1), None), Vec::new());
    }

    #[test]
    fn refunds_take_out_what_they_paid_less_the_vat_given_back() {
        assert_eq!(
            cash_income_of(OperationKind::Sale, 11_600, 1_600, 11_600, 0),
            Ok(10_000)
        );
        assert_eq!(cash_income_of(OperationKind::Collection, 7, 0, 0, 0), Ok(7));
        assert_eq!(
            cash_income_of(OperationKind::CustomerReturn, 999, 1, -2_320, 320),
            Ok(-2_000)
        );
        assert_eq!(
            cash_income_of(OperationKind::SaleDiscount, 0, 0, -1_160, 160),
            Ok(-1_000)
        );
        assert!(matches!(
            cash_income_of(OperationKind::SaleDiscount, 0, 0, i64::MAX, 1),
            Err(StoreError::Backend(_))
        ));
        assert!(matches!(
            cash_income_of(OperationKind::Sale, i64::MIN, 1, 0, 0),
            Err(StoreError::Backend(_))
        ));
    }

    #[test]
    fn only_sales_collections_returns_and_discounts_have_cash_income() {
        for kind in OperationKind::ALL {
            let counted = matches!(
                kind,
                OperationKind::Sale
                    | OperationKind::Collection
                    | OperationKind::CustomerReturn
                    | OperationKind::SaleDiscount
            );
            assert_eq!(
                cash_income_of(*kind, 0, 0, 0, 0).is_ok(),
                counted,
                "{}",
                kind.key()
            );
        }
        assert_eq!(
            cash_income_of(OperationKind::Expense, 0, 0, -900, 0),
            Err(StoreError::Backend(
                "a expense operation has no cash income".to_owned()
            ))
        );
    }

    #[test]
    fn account_totals_sort_by_kind_key_and_category_bytewise() {
        use gridflow_core::SystemAccount;
        let total = |account: AccountRef, category: Option<u128>| AccountTotal {
            account,
            category_id: category.map(Uuid::from_u128),
            debit: 0,
            credit: 0,
        };
        let mut totals = vec![
            total(AccountRef::System(SystemAccount::Revenue), Some(2)),
            total(AccountRef::System(SystemAccount::Revenue), None),
            total(AccountRef::System(SystemAccount::OtherIncome), None),
            total(AccountRef::System(SystemAccount::Revenue), Some(1)),
            total(AccountRef::Money(Uuid::from_u128(0xB)), None),
            total(AccountRef::Money(Uuid::from_u128(0xA)), None),
            total(AccountRef::System(SystemAccount::FxGain), None),
        ];
        sort_account_totals(&mut totals);
        assert_eq!(
            totals,
            vec![
                total(AccountRef::Money(Uuid::from_u128(0xA)), None),
                total(AccountRef::Money(Uuid::from_u128(0xB)), None),
                total(AccountRef::System(SystemAccount::FxGain), None),
                total(AccountRef::System(SystemAccount::OtherIncome), None),
                total(AccountRef::System(SystemAccount::Revenue), None),
                total(AccountRef::System(SystemAccount::Revenue), Some(1)),
                total(AccountRef::System(SystemAccount::Revenue), Some(2)),
            ]
        );
    }

    #[test]
    fn daily_sums_leave_out_zero_days_and_refuse_overflow() {
        assert_eq!(
            sum_by_day([
                (day(1, 2), 1, 50),
                (day(1, 1), 1, 100),
                (day(1, 2), -1, 50),
                (day(1, 1), -1, 30),
            ]),
            Ok(vec![(day(1, 1), 70)])
        );
        assert!(matches!(
            sum_by_day([(day(1, 1), 1, i64::MAX), (day(1, 1), 1, 1)]),
            Err(StoreError::Backend(_))
        ));
        assert!(matches!(
            sum_by_day([(day(1, 1), -1, i64::MIN)]),
            Err(StoreError::Backend(_))
        ));
    }
}
