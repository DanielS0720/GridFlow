use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use super::{DateRange, IsrEstimate, margin_bp};
use crate::{AccountRef, CoreError, SystemAccount};

/// The net debit and credit of one account and category over a period, as the store sums them
/// from the ledger (Task 16). Both sides are never negative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountTotal {
    pub account: AccountRef,
    pub category_id: Option<Uuid>,
    pub debit: i64,
    pub credit: i64,
}

/// What a statement line stands for.
///
/// It serializes as a string: `"category:<uuid>"` (lowercase, hyphenated), `"uncategorized"`,
/// `"shrinkage"`, `"depreciation"`, `"fx_gain"`, `"fx_loss"` or `"other_uncategorized"`. The
/// derived order (the declaration order, categories by id) breaks ties between lines with the
/// same amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LineKey {
    /// Revenue, cost of sales, operating expenses, other income, other expenses or income tax
    /// posted to this category.
    Category(Uuid),
    /// Revenue, cost of sales, operating expenses or income tax posted without a category.
    Uncategorized,
    Shrinkage,
    Depreciation,
    FxGain,
    FxLoss,
    /// Other income or other expenses posted without a category. Asset disposals and inventory
    /// count adjustments both post there and cannot be told apart in the ledger.
    OtherUncategorized,
}

impl LineKey {
    /// The string form used by serde. It is stable: never change an existing value.
    pub fn key(&self) -> String {
        match self {
            LineKey::Category(id) => format!("category:{}", id.hyphenated()),
            LineKey::Uncategorized => "uncategorized".to_owned(),
            LineKey::Shrinkage => "shrinkage".to_owned(),
            LineKey::Depreciation => "depreciation".to_owned(),
            LineKey::FxGain => "fx_gain".to_owned(),
            LineKey::FxLoss => "fx_loss".to_owned(),
            LineKey::OtherUncategorized => "other_uncategorized".to_owned(),
        }
    }

    /// The inverse of [`LineKey::key`]. Only the exact forms [`LineKey::key`] produces are
    /// accepted, so a category id must be a lowercase hyphenated uuid.
    pub fn from_key(key: &str) -> Option<LineKey> {
        if let Some(id) = key.strip_prefix("category:") {
            let parsed = LineKey::Category(Uuid::parse_str(id).ok()?);
            return (parsed.key() == key).then_some(parsed);
        }
        match key {
            "uncategorized" => Some(LineKey::Uncategorized),
            "shrinkage" => Some(LineKey::Shrinkage),
            "depreciation" => Some(LineKey::Depreciation),
            "fx_gain" => Some(LineKey::FxGain),
            "fx_loss" => Some(LineKey::FxLoss),
            "other_uncategorized" => Some(LineKey::OtherUncategorized),
            _ => None,
        }
    }
}

impl Serialize for LineKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.key())
    }
}

impl<'de> Deserialize<'de> for LineKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<LineKey, D::Error> {
        let text = String::deserialize(deserializer)?;
        LineKey::from_key(&text)
            .ok_or_else(|| D::Error::custom(format!("unknown line key: {text}")))
    }
}

/// One line of a section: what it is and how much, in minor units of the base currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementLine {
    pub key: LineKey,
    pub amount: i64,
}

/// A group of lines and their sum. The lines are ordered by descending amount, then by key.
/// A line can be zero or negative (a category whose entries were mostly reversed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub lines: Vec<StatementLine>,
    pub total: i64,
}

impl Section {
    fn from_amounts(amounts: BTreeMap<LineKey, i64>) -> Result<Section, CoreError> {
        let mut lines: Vec<StatementLine> = amounts
            .into_iter()
            .map(|(key, amount)| StatementLine { key, amount })
            .collect();
        lines.sort_by(|a, b| b.amount.cmp(&a.amount).then_with(|| a.key.cmp(&b.key)));
        let mut total = 0i64;
        for line in &lines {
            total = total.checked_add(line.amount).ok_or(CoreError::Overflow)?;
        }
        Ok(Section { lines, total })
    }
}

/// The income statement of a period, built from the internal ledger (spec §7.4).
///
/// Revenue, cost of sales, expenses and income tax are positive when they are a normal
/// credit (revenue, other income) or debit (everything else) balance. Profits are signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeStatement {
    pub range: DateRange,
    pub revenue: Section,
    /// Cost of sales by category plus the [`LineKey::Shrinkage`] line.
    pub cost_of_sales: Section,
    pub gross_profit: i64,
    /// Operating expenses by category plus the [`LineKey::Depreciation`] line, which includes
    /// the depreciation not yet posted (`unposted_depreciation`).
    pub operating_expenses: Section,
    pub operating_profit: i64,
    /// Other income by category (uncategorized as [`LineKey::OtherUncategorized`]) plus the
    /// [`LineKey::FxGain`] line.
    pub other_income: Section,
    /// Other expenses by category (uncategorized as [`LineKey::OtherUncategorized`]) plus the
    /// [`LineKey::FxLoss`] line.
    pub other_expenses: Section,
    pub profit_before_tax: i64,
    /// The ISR posted to the ledger in the period. Informative when there is an estimate.
    pub income_tax_recorded: Section,
    pub isr_estimate: Option<IsrEstimate>,
    pub net_profit: i64,
    /// The depreciation of the period that is in `operating_expenses` but not in the ledger yet.
    pub unposted_depreciation: i64,
}

/// The section of the statement a ledger account feeds.
#[derive(Clone, Copy)]
enum Target {
    Revenue,
    CostOfSales,
    OperatingExpenses,
    OtherIncome,
    OtherExpenses,
    IncomeTax,
}

/// Which side of the account is its normal balance.
#[derive(Clone, Copy)]
enum Normal {
    Credit,
    Debit,
}

/// Where a ledger total goes on the statement, or `None` for the accounts that are not part of
/// it. Every account is named so that a new one has to be placed here.
fn classify(total: &AccountTotal) -> Option<(Target, LineKey, Normal)> {
    let by_category = total
        .category_id
        .map_or(LineKey::Uncategorized, LineKey::Category);
    let other_by_category = total
        .category_id
        .map_or(LineKey::OtherUncategorized, LineKey::Category);
    let account = match &total.account {
        AccountRef::System(account) => account,
        AccountRef::Money(_) => return None,
    };
    match account {
        SystemAccount::Revenue => Some((Target::Revenue, by_category, Normal::Credit)),
        SystemAccount::CostOfSales => Some((Target::CostOfSales, by_category, Normal::Debit)),
        SystemAccount::Shrinkage => Some((Target::CostOfSales, LineKey::Shrinkage, Normal::Debit)),
        SystemAccount::OperatingExpenses => {
            Some((Target::OperatingExpenses, by_category, Normal::Debit))
        }
        SystemAccount::Depreciation => Some((
            Target::OperatingExpenses,
            LineKey::Depreciation,
            Normal::Debit,
        )),
        SystemAccount::OtherIncome => {
            Some((Target::OtherIncome, other_by_category, Normal::Credit))
        }
        SystemAccount::FxGain => Some((Target::OtherIncome, LineKey::FxGain, Normal::Credit)),
        SystemAccount::OtherExpenses => {
            Some((Target::OtherExpenses, other_by_category, Normal::Debit))
        }
        SystemAccount::FxLoss => Some((Target::OtherExpenses, LineKey::FxLoss, Normal::Debit)),
        SystemAccount::IncomeTax => Some((Target::IncomeTax, by_category, Normal::Debit)),
        SystemAccount::Inventory
        | SystemAccount::AccountsReceivable
        | SystemAccount::AccountsPayable
        | SystemAccount::VatOutputPending
        | SystemAccount::VatOutputCollected
        | SystemAccount::VatInputPending
        | SystemAccount::VatInputPaid
        | SystemAccount::FixedAssets
        | SystemAccount::AccumulatedDepreciation
        | SystemAccount::OwnerEquity
        | SystemAccount::OpeningBalanceEquity => None,
    }
}

#[derive(Default)]
struct Amounts {
    revenue: BTreeMap<LineKey, i64>,
    cost_of_sales: BTreeMap<LineKey, i64>,
    operating_expenses: BTreeMap<LineKey, i64>,
    other_income: BTreeMap<LineKey, i64>,
    other_expenses: BTreeMap<LineKey, i64>,
    income_tax: BTreeMap<LineKey, i64>,
}

impl Amounts {
    fn add(&mut self, target: Target, key: LineKey, amount: i64) -> Result<(), CoreError> {
        let section = match target {
            Target::Revenue => &mut self.revenue,
            Target::CostOfSales => &mut self.cost_of_sales,
            Target::OperatingExpenses => &mut self.operating_expenses,
            Target::OtherIncome => &mut self.other_income,
            Target::OtherExpenses => &mut self.other_expenses,
            Target::IncomeTax => &mut self.income_tax,
        };
        let line = section.entry(key).or_insert(0);
        *line = line.checked_add(amount).ok_or(CoreError::Overflow)?;
        Ok(())
    }
}

/// `profit_before_tax` minus the tax that applies: the estimate when there is one, otherwise the
/// recorded ISR (owner decision D3-A).
fn net_after_tax(
    profit_before_tax: i64,
    recorded: &Section,
    estimate: Option<&IsrEstimate>,
) -> Result<i64, CoreError> {
    let tax = estimate.map_or(recorded.total, |estimate| estimate.amount);
    profit_before_tax
        .checked_sub(tax)
        .ok_or(CoreError::Overflow)
}

impl IncomeStatement {
    /// Builds the statement of `range` from the ledger `totals` of that range.
    ///
    /// - Revenue and other income are `credit - debit`; every cost and expense is
    ///   `debit - credit`, so a reversal lowers the line it reverses. Rows of the same account
    ///   and category are added together.
    /// - `unposted_depreciation` (the months of the range the close has not posted yet) is added
    ///   to the [`LineKey::Depreciation`] line.
    /// - Balance-sheet accounts and money accounts are ignored.
    /// - The net profit subtracts the recorded ISR; call [`IncomeStatement::apply_isr`] to use an
    ///   estimate instead.
    ///
    /// A negative debit, credit or `unposted_depreciation` is [`CoreError::InvalidAmount`]; any
    /// sum or difference that does not fit in an `i64` is [`CoreError::Overflow`].
    pub fn build(
        range: DateRange,
        totals: &[AccountTotal],
        unposted_depreciation: i64,
    ) -> Result<IncomeStatement, CoreError> {
        if unposted_depreciation < 0 {
            return Err(CoreError::InvalidAmount);
        }
        let mut amounts = Amounts::default();
        for total in totals {
            if total.debit < 0 || total.credit < 0 {
                return Err(CoreError::InvalidAmount);
            }
            let Some((target, key, normal)) = classify(total) else {
                continue;
            };
            let amount = match normal {
                Normal::Credit => total.credit.checked_sub(total.debit),
                Normal::Debit => total.debit.checked_sub(total.credit),
            }
            .ok_or(CoreError::Overflow)?;
            amounts.add(target, key, amount)?;
        }
        if unposted_depreciation != 0 {
            amounts.add(
                Target::OperatingExpenses,
                LineKey::Depreciation,
                unposted_depreciation,
            )?;
        }

        let revenue = Section::from_amounts(amounts.revenue)?;
        let cost_of_sales = Section::from_amounts(amounts.cost_of_sales)?;
        let operating_expenses = Section::from_amounts(amounts.operating_expenses)?;
        let other_income = Section::from_amounts(amounts.other_income)?;
        let other_expenses = Section::from_amounts(amounts.other_expenses)?;
        let income_tax_recorded = Section::from_amounts(amounts.income_tax)?;

        let gross_profit = revenue
            .total
            .checked_sub(cost_of_sales.total)
            .ok_or(CoreError::Overflow)?;
        let operating_profit = gross_profit
            .checked_sub(operating_expenses.total)
            .ok_or(CoreError::Overflow)?;
        let profit_before_tax = operating_profit
            .checked_add(other_income.total)
            .and_then(|profit| profit.checked_sub(other_expenses.total))
            .ok_or(CoreError::Overflow)?;
        let net_profit = net_after_tax(profit_before_tax, &income_tax_recorded, None)?;

        Ok(IncomeStatement {
            range,
            revenue,
            cost_of_sales,
            gross_profit,
            operating_expenses,
            operating_profit,
            other_income,
            other_expenses,
            profit_before_tax,
            income_tax_recorded,
            isr_estimate: None,
            net_profit,
            unposted_depreciation,
        })
    }

    /// Sets the ISR estimate and recomputes the net profit (owner decision D3-A).
    ///
    /// With an estimate, `net_profit = profit_before_tax - estimate.amount` and the recorded ISR
    /// stays in `income_tax_recorded` for information only. Without one, `net_profit =
    /// profit_before_tax - income_tax_recorded.total`. It is idempotent, and on an error the
    /// statement is left as it was.
    pub fn apply_isr(&mut self, estimate: Option<IsrEstimate>) -> Result<(), CoreError> {
        self.net_profit = net_after_tax(
            self.profit_before_tax,
            &self.income_tax_recorded,
            estimate.as_ref(),
        )?;
        self.isr_estimate = estimate;
        Ok(())
    }

    /// Gross profit as a share of revenue in basis points, `None` when revenue is not positive.
    pub fn gross_margin_bp(&self) -> Option<i64> {
        margin_bp(self.gross_profit, self.revenue.total)
    }

    /// Operating profit as a share of revenue in basis points, `None` when revenue is not
    /// positive.
    pub fn operating_margin_bp(&self) -> Option<i64> {
        margin_bp(self.operating_profit, self.revenue.total)
    }

    /// Net profit as a share of revenue in basis points, `None` when revenue is not positive.
    pub fn net_margin_bp(&self) -> Option<i64> {
        margin_bp(self.net_profit, self.revenue.total)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::{IsrBasis, IsrConfig, SystemAccount, TaxRegime, estimate_isr};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    const CAT_A: u128 = 0xa;
    const CAT_B: u128 = 0xb;
    const CAT_COST: u128 = 0xc;
    const CAT_RENT: u128 = 0xd;

    fn range() -> DateRange {
        let from = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2027, 3, 31).unwrap();
        DateRange::new(from, to).unwrap()
    }

    fn debit(account: SystemAccount, category: Option<u128>, amount: i64) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: category.map(id),
            debit: amount,
            credit: 0,
        }
    }

    fn credit(account: SystemAccount, category: Option<u128>, amount: i64) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: category.map(id),
            debit: 0,
            credit: amount,
        }
    }

    fn line(key: LineKey, amount: i64) -> StatementLine {
        StatementLine { key, amount }
    }

    fn reference_totals() -> Vec<AccountTotal> {
        vec![
            credit(SystemAccount::Revenue, Some(CAT_A), 700_000),
            credit(SystemAccount::Revenue, Some(CAT_B), 300_000),
            debit(SystemAccount::CostOfSales, Some(CAT_COST), 400_000),
            debit(SystemAccount::Shrinkage, None, 20_000),
            debit(SystemAccount::OperatingExpenses, Some(CAT_RENT), 150_000),
            debit(SystemAccount::Depreciation, None, 50_000),
            credit(SystemAccount::FxGain, None, 5_000),
            debit(SystemAccount::FxLoss, None, 2_000),
            debit(SystemAccount::OtherExpenses, None, 3_000),
            debit(SystemAccount::IncomeTax, None, 30_000),
        ]
    }

    fn reference() -> IncomeStatement {
        IncomeStatement::build(range(), &reference_totals(), 10_000).unwrap()
    }

    #[test]
    fn builds_the_reference_statement() {
        let s = reference();
        assert_eq!(s.range, range());
        assert_eq!(
            s.revenue,
            Section {
                lines: vec![
                    line(LineKey::Category(id(CAT_A)), 700_000),
                    line(LineKey::Category(id(CAT_B)), 300_000),
                ],
                total: 1_000_000,
            }
        );
        assert_eq!(
            s.cost_of_sales,
            Section {
                lines: vec![
                    line(LineKey::Category(id(CAT_COST)), 400_000),
                    line(LineKey::Shrinkage, 20_000),
                ],
                total: 420_000,
            }
        );
        assert_eq!(s.gross_profit, 580_000);
        assert_eq!(
            s.operating_expenses,
            Section {
                lines: vec![
                    line(LineKey::Category(id(CAT_RENT)), 150_000),
                    line(LineKey::Depreciation, 60_000),
                ],
                total: 210_000,
            }
        );
        assert_eq!(s.operating_profit, 370_000);
        assert_eq!(
            s.other_income,
            Section {
                lines: vec![line(LineKey::FxGain, 5_000)],
                total: 5_000,
            }
        );
        assert_eq!(
            s.other_expenses,
            Section {
                lines: vec![
                    line(LineKey::OtherUncategorized, 3_000),
                    line(LineKey::FxLoss, 2_000),
                ],
                total: 5_000,
            }
        );
        assert_eq!(s.profit_before_tax, 370_000);
        assert_eq!(
            s.income_tax_recorded,
            Section {
                lines: vec![line(LineKey::Uncategorized, 30_000)],
                total: 30_000,
            }
        );
        assert_eq!(s.isr_estimate, None);
        assert_eq!(s.net_profit, 340_000);
        assert_eq!(s.unposted_depreciation, 10_000);
        assert_eq!(s.gross_margin_bp(), Some(5_800));
        assert_eq!(s.operating_margin_bp(), Some(3_700));
        assert_eq!(s.net_margin_bp(), Some(3_400));
    }

    fn custom_estimate(s: &IncomeStatement) -> IsrEstimate {
        let config = IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(3_000),
            basis: Some(IsrBasis::OperatingProfit),
        };
        estimate_isr(&config, s.revenue.total, s.operating_profit, &[]).unwrap()
    }

    #[test]
    fn estimate_replaces_recorded_isr() {
        let mut s = reference();
        let estimate = custom_estimate(&s);
        assert_eq!(estimate.amount, 111_000);
        s.apply_isr(Some(estimate)).unwrap();
        assert_eq!(s.net_profit, 259_000);
        assert_eq!(s.isr_estimate, Some(estimate));
        assert_eq!(s.income_tax_recorded.total, 30_000);
        assert_eq!(s.profit_before_tax, 370_000);
        assert_eq!(s.net_margin_bp(), Some(2_590));
    }

    #[test]
    fn dropping_the_estimate_goes_back_to_recorded_isr() {
        let mut s = reference();
        let estimate = custom_estimate(&s);
        s.apply_isr(Some(estimate)).unwrap();
        s.apply_isr(None).unwrap();
        assert_eq!(s.isr_estimate, None);
        assert_eq!(s.net_profit, 340_000);
    }

    #[test]
    fn applying_the_same_estimate_twice_gives_the_same_net() {
        let mut s = reference();
        let estimate = custom_estimate(&s);
        s.apply_isr(Some(estimate)).unwrap();
        let once = s.clone();
        s.apply_isr(Some(estimate)).unwrap();
        assert_eq!(s, once);
    }

    #[test]
    fn reversals_net_out() {
        let mut totals = reference_totals();
        totals.push(debit(SystemAccount::Revenue, Some(CAT_A), 100_000));
        let s = IncomeStatement::build(range(), &totals, 10_000).unwrap();
        assert_eq!(
            s.revenue.lines,
            vec![
                line(LineKey::Category(id(CAT_A)), 600_000),
                line(LineKey::Category(id(CAT_B)), 300_000),
            ]
        );
        assert_eq!(s.revenue.total, 900_000);
        assert_eq!(s.gross_profit, 480_000);
        assert_eq!(s.net_profit, 240_000);
    }

    #[test]
    fn a_cancelled_expense_lowers_the_expense() {
        let mut totals = reference_totals();
        totals.push(credit(SystemAccount::CostOfSales, Some(CAT_COST), 100_000));
        let s = IncomeStatement::build(range(), &totals, 10_000).unwrap();
        assert_eq!(s.cost_of_sales.total, 320_000);
        assert_eq!(s.gross_profit, 680_000);
    }

    #[test]
    fn rows_of_the_same_account_and_category_merge() {
        let totals = vec![
            credit(SystemAccount::Revenue, Some(CAT_A), 100),
            credit(SystemAccount::Revenue, Some(CAT_A), 50),
            debit(SystemAccount::Revenue, Some(CAT_A), 30),
        ];
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(
            s.revenue.lines,
            vec![line(LineKey::Category(id(CAT_A)), 120)]
        );
    }

    #[test]
    fn zero_revenue_margins_are_none() {
        let totals = vec![debit(SystemAccount::OperatingExpenses, Some(CAT_RENT), 500)];
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(s.revenue.total, 0);
        assert_eq!(s.operating_profit, -500);
        assert_eq!(s.net_profit, -500);
        assert_eq!(s.gross_margin_bp(), None);
        assert_eq!(s.operating_margin_bp(), None);
        assert_eq!(s.net_margin_bp(), None);
    }

    #[test]
    fn a_loss_has_a_negative_margin() {
        let totals = vec![
            credit(SystemAccount::Revenue, Some(CAT_A), 1_000),
            debit(SystemAccount::OperatingExpenses, Some(CAT_RENT), 1_250),
        ];
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(s.operating_profit, -250);
        assert_eq!(s.operating_margin_bp(), Some(-2_500));
        assert_eq!(s.net_margin_bp(), Some(-2_500));
    }

    #[test]
    fn an_empty_ledger_gives_an_empty_statement() {
        let s = IncomeStatement::build(range(), &[], 0).unwrap();
        for section in [
            &s.revenue,
            &s.cost_of_sales,
            &s.operating_expenses,
            &s.other_income,
            &s.other_expenses,
            &s.income_tax_recorded,
        ] {
            assert!(section.lines.is_empty());
            assert_eq!(section.total, 0);
        }
        assert_eq!(s.gross_profit, 0);
        assert_eq!(s.operating_profit, 0);
        assert_eq!(s.profit_before_tax, 0);
        assert_eq!(s.net_profit, 0);
    }

    #[test]
    fn uncategorized_other_lines_share_one_key() {
        let totals = vec![
            credit(SystemAccount::OtherIncome, None, 700),
            credit(SystemAccount::OtherIncome, Some(CAT_A), 200),
            debit(SystemAccount::OtherExpenses, None, 400),
            debit(SystemAccount::OtherExpenses, Some(CAT_B), 100),
            credit(SystemAccount::Revenue, None, 900),
            debit(SystemAccount::OperatingExpenses, None, 300),
            debit(SystemAccount::CostOfSales, None, 250),
        ];
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(
            s.other_income.lines,
            vec![
                line(LineKey::OtherUncategorized, 700),
                line(LineKey::Category(id(CAT_A)), 200),
            ]
        );
        assert_eq!(
            s.other_expenses.lines,
            vec![
                line(LineKey::OtherUncategorized, 400),
                line(LineKey::Category(id(CAT_B)), 100),
            ]
        );
        assert_eq!(s.revenue.lines, vec![line(LineKey::Uncategorized, 900)]);
        assert_eq!(
            s.operating_expenses.lines,
            vec![line(LineKey::Uncategorized, 300)]
        );
        assert_eq!(
            s.cost_of_sales.lines,
            vec![line(LineKey::Uncategorized, 250)]
        );
    }

    #[test]
    fn lines_sort_by_descending_amount_then_key() {
        let totals = vec![
            credit(SystemAccount::Revenue, None, 100),
            credit(SystemAccount::Revenue, Some(CAT_B), 100),
            credit(SystemAccount::Revenue, Some(CAT_A), 100),
            credit(SystemAccount::Revenue, Some(CAT_COST), 500),
            debit(SystemAccount::Revenue, Some(CAT_RENT), 40),
        ];
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(
            s.revenue.lines,
            vec![
                line(LineKey::Category(id(CAT_COST)), 500),
                line(LineKey::Category(id(CAT_A)), 100),
                line(LineKey::Category(id(CAT_B)), 100),
                line(LineKey::Uncategorized, 100),
                line(LineKey::Category(id(CAT_RENT)), -40),
            ]
        );
        assert_eq!(s.revenue.total, 760);
    }

    #[test]
    fn unposted_depreciation_adds_to_posted_depreciation() {
        let posted = vec![debit(SystemAccount::Depreciation, None, 50_000)];
        let s = IncomeStatement::build(range(), &posted, 10_000).unwrap();
        assert_eq!(
            s.operating_expenses.lines,
            vec![line(LineKey::Depreciation, 60_000)]
        );
        assert_eq!(s.unposted_depreciation, 10_000);

        let unposted_only = IncomeStatement::build(range(), &[], 10_000).unwrap();
        assert_eq!(
            unposted_only.operating_expenses.lines,
            vec![line(LineKey::Depreciation, 10_000)]
        );
        assert_eq!(unposted_only.operating_profit, -10_000);

        let none = IncomeStatement::build(range(), &[], 0).unwrap();
        assert!(none.operating_expenses.lines.is_empty());
    }

    #[test]
    fn balance_sheet_and_money_accounts_are_ignored() {
        let mut totals = vec![credit(SystemAccount::Revenue, Some(CAT_A), 1_000)];
        for account in SystemAccount::ALL {
            let is_result_account = matches!(
                account,
                SystemAccount::Revenue
                    | SystemAccount::CostOfSales
                    | SystemAccount::Shrinkage
                    | SystemAccount::OperatingExpenses
                    | SystemAccount::Depreciation
                    | SystemAccount::OtherIncome
                    | SystemAccount::OtherExpenses
                    | SystemAccount::FxGain
                    | SystemAccount::FxLoss
                    | SystemAccount::IncomeTax
            );
            if !is_result_account {
                totals.push(debit(*account, Some(CAT_A), 777));
                totals.push(credit(*account, None, 555));
            }
        }
        totals.push(AccountTotal {
            account: AccountRef::Money(id(0x99)),
            category_id: None,
            debit: 9_999,
            credit: 8_888,
        });
        let s = IncomeStatement::build(range(), &totals, 0).unwrap();
        assert_eq!(s.revenue.total, 1_000);
        assert!(s.cost_of_sales.lines.is_empty());
        assert!(s.operating_expenses.lines.is_empty());
        assert!(s.other_income.lines.is_empty());
        assert!(s.other_expenses.lines.is_empty());
        assert!(s.income_tax_recorded.lines.is_empty());
        assert_eq!(s.net_profit, 1_000);
    }

    #[test]
    fn overflow_is_an_error() {
        let two_categories = vec![
            credit(SystemAccount::Revenue, Some(CAT_A), i64::MAX),
            credit(SystemAccount::Revenue, Some(CAT_B), 1),
        ];
        assert_eq!(
            IncomeStatement::build(range(), &two_categories, 0),
            Err(CoreError::Overflow)
        );

        let same_category = vec![
            credit(SystemAccount::Revenue, Some(CAT_A), i64::MAX),
            credit(SystemAccount::Revenue, Some(CAT_A), 1),
        ];
        assert_eq!(
            IncomeStatement::build(range(), &same_category, 0),
            Err(CoreError::Overflow)
        );

        let negative_cost = vec![
            credit(SystemAccount::Revenue, Some(CAT_A), i64::MAX),
            credit(SystemAccount::CostOfSales, Some(CAT_COST), 1),
        ];
        assert_eq!(
            IncomeStatement::build(range(), &negative_cost, 0),
            Err(CoreError::Overflow)
        );

        let depreciation = vec![debit(SystemAccount::Depreciation, None, i64::MAX)];
        assert_eq!(
            IncomeStatement::build(range(), &depreciation, 1),
            Err(CoreError::Overflow)
        );
    }

    #[test]
    fn applying_an_estimate_that_overflows_leaves_the_statement_untouched() {
        let totals = vec![debit(SystemAccount::OperatingExpenses, None, i64::MAX)];
        let mut s = IncomeStatement::build(range(), &totals, 0).unwrap();
        let before = s.clone();
        let estimate = IsrEstimate {
            regime: TaxRegime::Custom,
            basis_amount: 10,
            rate_bp: Some(2_000),
            amount: 2,
            exceeds_resico_limit: false,
        };
        assert_eq!(s.apply_isr(Some(estimate)), Err(CoreError::Overflow));
        assert_eq!(s, before);
    }

    #[test]
    fn negative_inputs_are_invalid_amounts() {
        let negative_debit = vec![debit(SystemAccount::Revenue, Some(CAT_A), -1)];
        assert_eq!(
            IncomeStatement::build(range(), &negative_debit, 0),
            Err(CoreError::InvalidAmount)
        );
        let negative_credit = vec![credit(SystemAccount::Revenue, Some(CAT_A), -1)];
        assert_eq!(
            IncomeStatement::build(range(), &negative_credit, 0),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            IncomeStatement::build(range(), &[], -1),
            Err(CoreError::InvalidAmount)
        );
    }

    #[test]
    fn line_keys_serialize_as_strings() {
        let cases = [
            (LineKey::Uncategorized, "uncategorized"),
            (LineKey::Shrinkage, "shrinkage"),
            (LineKey::Depreciation, "depreciation"),
            (LineKey::FxGain, "fx_gain"),
            (LineKey::FxLoss, "fx_loss"),
            (LineKey::OtherUncategorized, "other_uncategorized"),
        ];
        for (key, text) in cases {
            assert_eq!(key.key(), text);
            assert_eq!(LineKey::from_key(text), Some(key));
            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(json, format!("\"{text}\""));
            assert_eq!(serde_json::from_str::<LineKey>(&json).unwrap(), key);
        }
        let category = LineKey::Category(id(0xabc));
        let text = "category:00000000-0000-0000-0000-000000000abc";
        assert_eq!(category.key(), text);
        let json = serde_json::to_string(&category).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(serde_json::from_str::<LineKey>(&json).unwrap(), category);
    }

    #[test]
    fn line_keys_reject_anything_else() {
        for bad in [
            "",
            "asset_disposal",
            "Shrinkage",
            "category:",
            "category:not-a-uuid",
            "category:00000000-0000-0000-0000-000000000ABC",
            "category:00000000000000000000000000000abc",
            "category:{00000000-0000-0000-0000-000000000abc}",
            "category: 00000000-0000-0000-0000-000000000abc",
            "Category:00000000-0000-0000-0000-000000000abc",
        ] {
            assert_eq!(LineKey::from_key(bad), None, "{bad}");
            let json = serde_json::to_string(bad).unwrap();
            assert!(serde_json::from_str::<LineKey>(&json).is_err(), "{bad}");
        }
        assert!(serde_json::from_str::<LineKey>("7").is_err());
    }
}
