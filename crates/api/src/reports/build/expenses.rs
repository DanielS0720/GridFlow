//! The expense breakdown of a range: the expense sections of the income statement, so the two
//! reports can never disagree.

use std::collections::BTreeMap;

use gridflow_core::{CoreError, IncomeStatement, LineKey, Section, margin_bp};

use super::income::data_error;
use crate::error::ApiError;

/// The levels of the breakdown, in the order of the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpenseLevel {
    CostOfSales,
    OperatingExpenses,
    OtherExpenses,
    /// The ISR recorded in the period, an actual expense even while an estimate is on.
    IncomeTax,
}

impl ExpenseLevel {
    pub const ALL: [ExpenseLevel; 4] = [
        ExpenseLevel::CostOfSales,
        ExpenseLevel::OperatingExpenses,
        ExpenseLevel::OtherExpenses,
        ExpenseLevel::IncomeTax,
    ];

    /// The stable key. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            ExpenseLevel::CostOfSales => "cost_of_sales",
            ExpenseLevel::OperatingExpenses => "operating_expenses",
            ExpenseLevel::OtherExpenses => "other_expenses",
            ExpenseLevel::IncomeTax => "income_tax",
        }
    }

    /// The statement section the level shows.
    pub fn section<'a>(&self, statement: &'a IncomeStatement) -> &'a Section {
        match self {
            ExpenseLevel::CostOfSales => &statement.cost_of_sales,
            ExpenseLevel::OperatingExpenses => &statement.operating_expenses,
            ExpenseLevel::OtherExpenses => &statement.other_expenses,
            ExpenseLevel::IncomeTax => &statement.income_tax_recorded,
        }
    }
}

/// An amount of the current range and the same amount in the comparison ranges asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compared {
    pub amount: i64,
    /// Basis points of the total expenses; `None` when that total is not positive.
    pub share_bp: Option<i64>,
    pub previous: Option<i64>,
    pub last_year: Option<i64>,
}

/// One line of a level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakdownLine {
    pub key: LineKey,
    pub figures: Compared,
}

/// One level and its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakdownLevel {
    pub level: ExpenseLevel,
    pub lines: Vec<BreakdownLine>,
    pub total: Compared,
}

/// The expense breakdown: four levels and the total of all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseBreakdown {
    pub levels: Vec<BreakdownLevel>,
    pub total: Compared,
}

/// Each amount as basis points of `total`, rounded half away from zero, with the remainder that
/// rounding leaves given to the largest amount (the first one on a tie), so the shares add up to
/// exactly 10 000. When `total <= 0`, or a share does not fit, every share is `None`.
pub fn shares_bp(amounts: &[i64], total: i64) -> Vec<Option<i64>> {
    let rounded: Option<Vec<i64>> = amounts.iter().map(|a| margin_bp(*a, total)).collect();
    let Some(mut shares) = rounded else {
        return vec![None; amounts.len()];
    };
    let largest = amounts
        .iter()
        .enumerate()
        .max_by(|(i, a), (j, b)| a.cmp(b).then(j.cmp(i)))
        .map(|(index, _)| index);
    if let Some(index) = largest {
        let sum = shares.iter().try_fold(0i64, |sum, s| sum.checked_add(*s));
        let adjusted = sum
            .and_then(|sum| 10_000i64.checked_sub(sum))
            .and_then(|remainder| shares[index].checked_add(remainder));
        match adjusted {
            Some(share) => shares[index] = share,
            None => return vec![None; amounts.len()],
        }
    }
    shares.into_iter().map(Some).collect()
}

fn amounts_by_key(section: &Section) -> BTreeMap<LineKey, i64> {
    section
        .lines
        .iter()
        .map(|line| (line.key, line.amount))
        .collect()
}

fn total_of(statement: &IncomeStatement) -> Result<i64, ApiError> {
    ExpenseLevel::ALL
        .iter()
        .try_fold(0i64, |sum, level| {
            sum.checked_add(level.section(statement).total)
        })
        .ok_or_else(|| data_error("total expenses", CoreError::Overflow))
}

/// The breakdown of `current`, compared line by line with the statements of the comparison
/// ranges. A line of a comparison range that the current range does not have is listed with a
/// current amount of 0, so each level's comparison totals are the sums of its lines. Lines are
/// by descending current amount, then by key. Shares are of the total of every level, over all
/// lines together and over the levels together, each adding up to 10 000 (see [`shares_bp`]).
pub fn breakdown(
    current: &IncomeStatement,
    previous: Option<&IncomeStatement>,
    last_year: Option<&IncomeStatement>,
) -> Result<ExpenseBreakdown, ApiError> {
    let total = total_of(current)?;
    let mut levels = Vec::new();
    for level in ExpenseLevel::ALL {
        let now = amounts_by_key(level.section(current));
        let before = previous.map(|s| amounts_by_key(level.section(s)));
        let year_ago = last_year.map(|s| amounts_by_key(level.section(s)));
        let mut keys: Vec<LineKey> = now.keys().copied().collect();
        for other in [&before, &year_ago].into_iter().flatten() {
            keys.extend(other.keys().filter(|key| !now.contains_key(key)));
        }
        keys.sort();
        keys.dedup();
        let mut lines: Vec<BreakdownLine> = keys
            .into_iter()
            .map(|key| BreakdownLine {
                key,
                figures: Compared {
                    amount: now.get(&key).copied().unwrap_or(0),
                    share_bp: None,
                    previous: before.as_ref().map(|m| m.get(&key).copied().unwrap_or(0)),
                    last_year: year_ago.as_ref().map(|m| m.get(&key).copied().unwrap_or(0)),
                },
            })
            .collect();
        lines.sort_by(|a, b| {
            b.figures
                .amount
                .cmp(&a.figures.amount)
                .then_with(|| a.key.cmp(&b.key))
        });
        levels.push(BreakdownLevel {
            level,
            lines,
            total: Compared {
                amount: level.section(current).total,
                share_bp: None,
                previous: previous.map(|s| level.section(s).total),
                last_year: last_year.map(|s| level.section(s).total),
            },
        });
    }

    let line_amounts: Vec<i64> = levels
        .iter()
        .flat_map(|level| level.lines.iter().map(|line| line.figures.amount))
        .collect();
    let mut line_shares = shares_bp(&line_amounts, total).into_iter();
    for level in &mut levels {
        for line in &mut level.lines {
            line.figures.share_bp = line_shares.next().flatten();
        }
    }
    let level_amounts: Vec<i64> = levels.iter().map(|level| level.total.amount).collect();
    for (level, share) in levels.iter_mut().zip(shares_bp(&level_amounts, total)) {
        level.total.share_bp = share;
    }

    Ok(ExpenseBreakdown {
        levels,
        total: Compared {
            amount: total,
            share_bp: None,
            previous: previous.map(total_of).transpose()?,
            last_year: last_year.map(total_of).transpose()?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_round_and_the_largest_absorbs_the_remainder() {
        let shares = shares_bp(&[40_000, 10_000, 10_000, 5_000, 6_000], 71_000);
        assert_eq!(
            shares,
            vec![Some(5_635), Some(1_408), Some(1_408), Some(704), Some(845)]
        );
        let thirds = shares_bp(&[1, 1, 1], 3);
        assert_eq!(thirds, vec![Some(3_334), Some(3_333), Some(3_333)]);
        let over = shares_bp(&[2, 2, 2], 6);
        assert_eq!(over.iter().flatten().sum::<i64>(), 10_000);
    }

    #[test]
    fn shares_with_negative_lines_still_add_up() {
        let shares = shares_bp(&[15_001, -5_000, 3], 10_004);
        assert_eq!(shares.iter().flatten().sum::<i64>(), 10_000);
        assert_eq!(shares[1], Some(-4_998));
    }

    #[test]
    fn no_shares_without_a_positive_total() {
        assert_eq!(shares_bp(&[0, 0], 0), vec![None, None]);
        assert_eq!(shares_bp(&[5, -10], -5), vec![None, None]);
        assert_eq!(shares_bp(&[], 0), Vec::<Option<i64>>::new());
        assert_eq!(shares_bp(&[], 10), Vec::<Option<i64>>::new());
    }
}
