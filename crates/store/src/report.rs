//! Reads for reports (D4-A): each engine sums in SQL only what is easy to keep identical on
//! both, inside one read-only snapshot per report, and `gridflow-core` builds the statements.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{Datelike, Months, NaiveDate};
use gridflow_core::{AccountRef, AccountTotal, DateRange, Quantity};
use uuid::Uuid;

use crate::{
    FixedAsset, OpenItem, OpenItemKind, OperationKind, OperationLine, StockRow, StoreError,
};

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

/// An open item as it stood on a date, from [`ReportReader::open_items_at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItemAt {
    /// The item with `outstanding`, `outstanding_base` and `vat_pending_base` as they stood on
    /// the date, and `active` set. The other fields are as stored.
    pub item: OpenItem,
    /// The date of the operation that created the item.
    pub document_date: NaiveDate,
    /// The name of the item's contact, if it has one.
    pub contact_name: Option<String>,
}

/// One money movement, with the operation that made it, from
/// [`ReportReader::money_movements_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyMovementRow {
    /// The operation's date.
    pub date: NaiveDate,
    pub operation_id: Uuid,
    pub kind: OperationKind,
    /// The operation's memo.
    pub memo: String,
    pub account_id: Uuid,
    /// In minor units of the account's currency.
    pub amount: i64,
    /// The same movement in the base currency.
    pub amount_base: i64,
}

/// A fixed asset as it stood on a date, from [`ReportReader::fixed_assets_at`].
///
/// Two consistent pairs feed [`projected_depreciation`](gridflow_core::projected_depreciation):
/// `(asset.accumulated_base, asset.depreciated_through)`, the depreciation posted so far and the
/// month it reaches, and `(accumulated_at, depreciated_through_at)`, the same on the date. In
/// each pair the accumulation is what was posted up to that month, as the projection requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedAssetAt {
    /// The asset as it is stored now.
    pub asset: FixedAsset,
    /// The date of the `asset_purchase` or `opening` operation that brought it in.
    pub acquired_on: NaiveDate,
    /// The depreciation posted on or before the date (an opening's loaded accumulation
    /// included): `asset.accumulated_base` less the depreciation dated after it.
    pub accumulated_at: i64,
    /// The month end `accumulated_at` reaches: the date of the last depreciation posted on or
    /// before the date or, without one, the month end an opening loaded the asset through
    /// (the end of the opening's month), and `None` for a purchased asset never depreciated by
    /// then.
    pub depreciated_through_at: Option<NaiveDate>,
    /// The date of the asset's disposal, when a disposal is in force on the date.
    pub disposed_on: Option<NaiveDate>,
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

    /// What was in stock at the end of `date`, one row per product with something on hand or
    /// some value, by product id.
    ///
    /// An effect is **in force at D** when its operation is dated on or before D and is not
    /// cancelled on or before D. For a product that is not serial tracked, `on_hand` is the
    /// `qty_in` of its layers in force less what consumptions in force took from them, and
    /// `value_base` their original cost (`cost_in` now plus the cost adjustments in force now)
    /// less the cost adjustments and the consumption costs in force. For a serial-tracked
    /// product, a unit counts when its `in` movements in force outnumber its `out` movements in
    /// force by one; its value is the cost of those `in` movements less that of those `out`
    /// movements and less its cost adjustments in force, which is the cost it last came in at,
    /// lowered by the adjustments made since. A total that does not fit in an `i64` fails with
    /// [`StoreError::Backend`].
    async fn stock_at(&mut self, date: NaiveDate) -> Result<Vec<StockRow>, StoreError>;

    /// The open items of `kind` with something outstanding at the end of `date`, as
    /// [`sort_open_items_at`] orders them: those whose operation is in force on `date` (see
    /// [`ReportReader::stock_at`]).
    ///
    /// `outstanding` is `original` less the `amount` of the settlements in force.
    /// `outstanding_base` is the base value the item was created with less the `carrying_base`
    /// of the settlements in force, and `vat_pending_base` the VAT pending it was created with
    /// less their `vat_base`. The values at creation are stored apart, so an item whose own
    /// operation was cancelled later (which zeroes its outstanding values) still shows them on
    /// earlier dates. Items with nothing outstanding are left out.
    async fn open_items_at(
        &mut self,
        kind: OpenItemKind,
        date: NaiveDate,
    ) -> Result<Vec<OpenItemAt>, StoreError>;

    /// For every money account, inactive ones included, the sums of `amount` and `amount_base`
    /// of the movements of operations dated on or before `date`, as `(account id, amount,
    /// amount_base)`, oldest account first, as
    /// [`Store::money_account_balances`](crate::Store::money_account_balances). A cancellation
    /// writes negated copies of the movements it undoes on its own date, so these are plain
    /// sums.
    async fn money_balances_at(
        &mut self,
        date: NaiveDate,
    ) -> Result<Vec<(Uuid, i64, i64)>, StoreError>;

    /// For every money account, inactive ones included, oldest first, what came in and what went
    /// out over the operations dated in `range`, in the account's currency, as `(account id,
    /// inflow, outflow)`. Both are positive sums: a movement with a positive `amount` is an
    /// inflow, one with a negative `amount` an outflow. A cancelled movement is not netted
    /// against its original: the negated copy its cancellation wrote counts on the
    /// cancellation's date, as an outflow for a cancelled receipt and an inflow for a cancelled
    /// payment. So the balance at the day before the range plus the inflows less the outflows
    /// is the balance at its end, however many movements [`ReportReader::money_movements_in`]
    /// lists. The base-currency balance comes from [`ReportReader::money_balances_at`].
    async fn money_flows_in(
        &mut self,
        range: DateRange,
    ) -> Result<Vec<(Uuid, i64, i64)>, StoreError>;

    /// The money movements of the operations dated in `range`, by date, operation id and
    /// movement id, at most `limit` of them, and whether more were left out.
    async fn money_movements_in(
        &mut self,
        range: DateRange,
        limit: u32,
    ) -> Result<(Vec<MoneyMovementRow>, bool), StoreError>;

    /// The fixed assets whose `asset_purchase` or `opening` operation is in force at the end of
    /// `date` (see [`ReportReader::stock_at`]), by id, disposed ones included, as described on
    /// [`FixedAssetAt`]. Depreciation operations cannot be cancelled, so the depreciation dated
    /// after `date` is all that `accumulated_at` takes off.
    async fn fixed_assets_at(&mut self, date: NaiveDate) -> Result<Vec<FixedAssetAt>, StoreError>;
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

/// What an engine sums for [`ReportReader::stock_at`] over the layers in force of one product
/// that is not serial tracked. Quantities are in thousandths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSums {
    pub product_id: Uuid,
    /// The `qty_in` of the layers.
    pub qty_in: i64,
    /// What consumptions in force took from them.
    pub qty_out: i64,
    /// The `cost_in` of the layers, as stored now.
    pub cost_in: i64,
    /// Their cost adjustments in force now, which `cost_in` already has taken off.
    pub adjusted_now: i64,
    /// Their cost adjustments in force on the date.
    pub adjusted_at: i64,
    /// The cost of the consumptions in force.
    pub cost_out: i64,
}

/// What an engine sums for [`ReportReader::stock_at`] over the units of one serial-tracked
/// product that are in stock on the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerialSums {
    pub product_id: Uuid,
    pub units: i64,
    /// The cost of their `in` movements in force.
    pub cost_in: i64,
    /// The cost of their `out` movements in force.
    pub cost_out: i64,
    /// Their cost adjustments in force on the date.
    pub adjusted_at: i64,
}

fn overflow(what: &str) -> StoreError {
    StoreError::Backend(format!("{what} does not fit in an i64"))
}

fn checked(value: Option<i64>, what: &str) -> Result<i64, StoreError> {
    value.ok_or_else(|| overflow(what))
}

/// The rows of [`ReportReader::stock_at`] from the engines' sums, with checked arithmetic: one
/// per product with something on hand or some value, by product id.
pub fn stock_rows(
    layers: &[LayerSums],
    serials: &[SerialSums],
) -> Result<Vec<StockRow>, StoreError> {
    const WHAT: &str = "a product's stock on a date";
    let mut rows = Vec::with_capacity(layers.len() + serials.len());
    for sums in layers {
        let on_hand = checked(sums.qty_in.checked_sub(sums.qty_out), WHAT)?;
        let value_base = checked(
            sums.cost_in
                .checked_add(sums.adjusted_now)
                .and_then(|cost| cost.checked_sub(sums.adjusted_at))
                .and_then(|cost| cost.checked_sub(sums.cost_out)),
            WHAT,
        )?;
        rows.push(StockRow {
            product_id: sums.product_id,
            on_hand: Quantity::from_milli(on_hand),
            value_base,
        });
    }
    for sums in serials {
        let on_hand = checked(sums.units.checked_mul(1_000), WHAT)?;
        let value_base = checked(
            sums.cost_in
                .checked_sub(sums.cost_out)
                .and_then(|cost| cost.checked_sub(sums.adjusted_at)),
            WHAT,
        )?;
        rows.push(StockRow {
            product_id: sums.product_id,
            on_hand: Quantity::from_milli(on_hand),
            value_base,
        });
    }
    rows.retain(|row| row.on_hand != Quantity::ZERO || row.value_base != 0);
    rows.sort_by_key(|row| row.product_id);
    Ok(rows)
}

/// What an engine reads for [`ReportReader::open_items_at`] about one open item: the base value
/// and VAT pending it was created with, and the sums of the `amount`, `carrying_base` and
/// `vat_base` of its settlements in force on the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettledSums {
    pub original_base: i64,
    pub original_vat_pending_base: i64,
    pub amount_at: i64,
    pub carrying_at: i64,
    pub vat_at: i64,
}

/// One row of [`ReportReader::open_items_at`] from the stored item and its settlement sums, or
/// `None` when nothing was outstanding on the date. Checked arithmetic.
pub fn open_item_at(
    item: OpenItem,
    document_date: NaiveDate,
    contact_name: Option<String>,
    sums: SettledSums,
) -> Result<Option<OpenItemAt>, StoreError> {
    const WHAT: &str = "an open item's balance on a date";
    let outstanding = checked(item.original.checked_sub(sums.amount_at), WHAT)?;
    if outstanding <= 0 {
        return Ok(None);
    }
    let outstanding_base = checked(sums.original_base.checked_sub(sums.carrying_at), WHAT)?;
    let vat_pending_base = checked(
        sums.original_vat_pending_base.checked_sub(sums.vat_at),
        WHAT,
    )?;
    Ok(Some(OpenItemAt {
        item: OpenItem {
            outstanding,
            outstanding_base,
            vat_pending_base,
            active: true,
            ..item
        },
        document_date,
        contact_name,
    }))
}

/// Puts open items in the order [`ReportReader::open_items_at`] promises: by due date, those
/// without one last, then by id.
pub fn sort_open_items_at(items: &mut [OpenItemAt]) {
    items.sort_by_key(|row| (row.item.due_date.is_none(), row.item.due_date, row.item.id));
}

/// The last day of `date`'s month.
pub fn month_end(date: NaiveDate) -> NaiveDate {
    let first = date.with_day(1).unwrap_or(date);
    first
        .checked_add_months(Months::new(1))
        .and_then(|next| next.pred_opt())
        .unwrap_or(NaiveDate::MAX)
}

/// One row of [`ReportReader::fixed_assets_at`] from the stored asset and what an engine read
/// for the date: `later_depreciation`, the depreciation dated after it; `last_depreciation`, the
/// date of the last one on or before it; and whether an `opening` loaded the asset. Checked
/// arithmetic.
pub fn fixed_asset_at(
    asset: FixedAsset,
    acquired_on: NaiveDate,
    loaded_by_opening: bool,
    later_depreciation: i64,
    last_depreciation: Option<NaiveDate>,
    disposed_on: Option<NaiveDate>,
) -> Result<FixedAssetAt, StoreError> {
    let accumulated_at = checked(
        asset.accumulated_base.checked_sub(later_depreciation),
        "a fixed asset's depreciation on a date",
    )?;
    let depreciated_through_at =
        last_depreciation.or_else(|| loaded_by_opening.then(|| month_end(acquired_on)));
    Ok(FixedAssetAt {
        asset,
        acquired_on,
        accumulated_at,
        depreciated_through_at,
        disposed_on,
    })
}

/// [`ReportReader::money_flows_in`] from the engines' sums of positive and of negative amounts
/// per account. Checked arithmetic.
pub fn money_flows(
    sums: impl IntoIterator<Item = (Uuid, i64, i64)>,
) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
    sums.into_iter()
        .map(|(id, inflow, negative)| {
            Ok((
                id,
                inflow,
                checked(negative.checked_neg(), "a money outflow")?,
            ))
        })
        .collect()
}

/// The first `limit` of `rows`, which an engine read with a limit one higher, and whether
/// there were more, as [`ReportReader::money_movements_in`] returns them.
pub fn truncate_to<T>(mut rows: Vec<T>, limit: u32) -> (Vec<T>, bool) {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    (rows, truncated)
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

    #[test]
    fn stock_rows_value_layers_and_units_and_skip_empty_products() {
        let product = |n| Uuid::from_u128(n);
        let layers = [
            LayerSums {
                product_id: product(2),
                qty_in: 20_000,
                qty_out: 12_000,
                cost_in: 2_000,
                adjusted_now: 200,
                adjusted_at: 200,
                cost_out: 1_200,
            },
            LayerSums {
                product_id: product(3),
                qty_in: 1_000,
                qty_out: 1_000,
                cost_in: 100,
                adjusted_now: 0,
                adjusted_at: 0,
                cost_out: 100,
            },
        ];
        let serials = [SerialSums {
            product_id: product(1),
            units: 2,
            cost_in: 1_500,
            cost_out: 500,
            adjusted_at: 100,
        }];
        assert_eq!(
            stock_rows(&layers, &serials),
            Ok(vec![
                StockRow {
                    product_id: product(1),
                    on_hand: Quantity::from_milli(2_000),
                    value_base: 900,
                },
                StockRow {
                    product_id: product(2),
                    on_hand: Quantity::from_milli(8_000),
                    value_base: 800,
                },
            ])
        );
        let huge = LayerSums {
            cost_in: i64::MAX,
            adjusted_now: 1,
            ..layers[1]
        };
        assert!(matches!(
            stock_rows(&[huge], &[]),
            Err(StoreError::Backend(_))
        ));
        let many = SerialSums {
            units: i64::MAX,
            ..serials[0]
        };
        assert!(matches!(
            stock_rows(&[], &[many]),
            Err(StoreError::Backend(_))
        ));
    }

    #[test]
    fn open_items_at_start_from_the_base_they_were_created_with() {
        let item = OpenItem {
            id: Uuid::from_u128(1),
            operation_id: Uuid::from_u128(2),
            kind: OpenItemKind::Receivable,
            contact_id: None,
            currency: gridflow_core::Currency::parse("USD").expect("a currency"),
            due_date: None,
            original: 10_000,
            outstanding: 6_000,
            outstanding_base: 120_000,
            vat_pending_base: 600,
            active: true,
        };
        let sums = SettledSums {
            original_base: 200_000,
            original_vat_pending_base: 1_000,
            amount_at: 0,
            carrying_at: 0,
            vat_at: 0,
        };
        let found = open_item_at(item.clone(), day(1, 15), Some("Cliente".into()), sums)
            .expect("no overflow")
            .expect("something outstanding");
        assert_eq!(
            (
                found.item.outstanding,
                found.item.outstanding_base,
                found.item.vat_pending_base
            ),
            (10_000, 200_000, 1_000)
        );
        assert_eq!(found.document_date, day(1, 15));
        assert_eq!(found.contact_name.as_deref(), Some("Cliente"));
        let settled = SettledSums {
            amount_at: 10_000,
            ..sums
        };
        assert_eq!(
            open_item_at(item.clone(), day(1, 15), None, settled),
            Ok(None)
        );
        let huge = SettledSums {
            carrying_at: i64::MIN,
            ..sums
        };
        assert!(matches!(
            open_item_at(item, day(1, 15), None, huge),
            Err(StoreError::Backend(_))
        ));
    }

    #[test]
    fn open_items_at_sort_by_due_date_with_undated_last() {
        let row = |id: u128, due: Option<NaiveDate>| OpenItemAt {
            item: OpenItem {
                id: Uuid::from_u128(id),
                operation_id: Uuid::from_u128(9),
                kind: OpenItemKind::Payable,
                contact_id: None,
                currency: gridflow_core::Currency::parse("MXN").expect("a currency"),
                due_date: due,
                original: 1,
                outstanding: 1,
                outstanding_base: 1,
                vat_pending_base: 0,
                active: true,
            },
            document_date: day(1, 1),
            contact_name: None,
        };
        let mut rows = vec![
            row(1, None),
            row(4, Some(day(2, 1))),
            row(3, Some(day(1, 5))),
            row(2, Some(day(2, 1))),
        ];
        sort_open_items_at(&mut rows);
        let ids: Vec<u128> = rows.iter().map(|row| row.item.id.as_u128()).collect();
        assert_eq!(ids, vec![3, 2, 4, 1]);
    }

    #[test]
    fn month_ends() {
        assert_eq!(month_end(day(1, 10)), day(1, 31));
        assert_eq!(month_end(day(2, 1)), day(2, 28));
        assert_eq!(
            month_end(NaiveDate::from_ymd_opt(2028, 2, 29).expect("a leap day")),
            NaiveDate::from_ymd_opt(2028, 2, 29).expect("a leap day")
        );
        assert_eq!(month_end(day(12, 31)), day(12, 31));
    }

    #[test]
    fn fixed_assets_at_pair_accumulation_with_its_month() {
        let asset = FixedAsset {
            id: Uuid::from_u128(1),
            operation_id: Uuid::from_u128(2),
            name: "Desk".into(),
            category: gridflow_core::AssetCategory::Furniture,
            cost_base: 12_000,
            annual_rate_bp: 1_000,
            in_service_date: day(1, 1),
            depreciated_through: Some(day(3, 31)),
            accumulated_base: 2_200,
            status: crate::AssetStatus::Active,
            disposal_operation_id: None,
        };
        let opened =
            fixed_asset_at(asset.clone(), day(1, 15), true, 200, None, None).expect("no overflow");
        assert_eq!(
            (opened.accumulated_at, opened.depreciated_through_at),
            (2_000, Some(day(1, 31))),
            "an opening's asset is loaded through the opening's month end"
        );
        let bought = fixed_asset_at(asset.clone(), day(1, 15), false, 2_200, None, None)
            .expect("no overflow");
        assert_eq!(
            (bought.accumulated_at, bought.depreciated_through_at),
            (0, None)
        );
        let later = fixed_asset_at(
            asset.clone(),
            day(1, 15),
            true,
            100,
            Some(day(2, 28)),
            Some(day(3, 10)),
        )
        .expect("no overflow");
        assert_eq!(
            (
                later.accumulated_at,
                later.depreciated_through_at,
                later.disposed_on
            ),
            (2_100, Some(day(2, 28)), Some(day(3, 10)))
        );
        assert!(matches!(
            fixed_asset_at(asset, day(1, 15), false, i64::MIN, None, None),
            Err(StoreError::Backend(_))
        ));
    }

    #[test]
    fn money_flows_turn_outflows_positive() {
        let id = Uuid::from_u128(7);
        assert_eq!(money_flows([(id, 700, -900)]), Ok(vec![(id, 700, 900)]));
        assert!(matches!(
            money_flows([(id, 0, i64::MIN)]),
            Err(StoreError::Backend(_))
        ));
    }

    #[test]
    fn truncation_keeps_the_limit_and_says_whether_more_were_read() {
        assert_eq!(truncate_to(vec![1, 2, 3], 2), (vec![1, 2], true));
        assert_eq!(truncate_to(vec![1, 2], 2), (vec![1, 2], false));
        assert_eq!(truncate_to(vec![1], 0), (Vec::new(), true));
        assert_eq!(truncate_to(Vec::<i32>::new(), 0), (Vec::new(), false));
    }
}
