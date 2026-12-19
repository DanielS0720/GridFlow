//! Test-only models and options shared by the layout and hit-testing tests.

use chrono::NaiveDate;
use uuid::Uuid;

use super::{LayoutOptions, SankeyLink, SankeyModel, SankeyNode, SankeyNodeId, from_statement};
use crate::{AccountRef, AccountTotal, DateRange, IncomeStatement, SystemAccount};

const CAT_A: u128 = 0xa;
const CAT_B: u128 = 0xb;
const CAT_COST: u128 = 0xc;
const CAT_RENT: u128 = 0xd;

fn total(account: SystemAccount, category: Option<u128>, debit: i64, credit: i64) -> AccountTotal {
    AccountTotal {
        account: AccountRef::System(account),
        category_id: category.map(Uuid::from_u128),
        debit,
        credit,
    }
}

/// The Task 11 reference statement.
pub(super) fn reference_statement() -> IncomeStatement {
    let from = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
    let to = NaiveDate::from_ymd_opt(2027, 3, 31).unwrap();
    let totals = [
        total(SystemAccount::Revenue, Some(CAT_A), 0, 700_000),
        total(SystemAccount::Revenue, Some(CAT_B), 0, 300_000),
        total(SystemAccount::CostOfSales, Some(CAT_COST), 400_000, 0),
        total(SystemAccount::Shrinkage, None, 20_000, 0),
        total(SystemAccount::OperatingExpenses, Some(CAT_RENT), 150_000, 0),
        total(SystemAccount::Depreciation, None, 50_000, 0),
        total(SystemAccount::FxGain, None, 0, 5_000),
        total(SystemAccount::FxLoss, None, 2_000, 0),
        total(SystemAccount::OtherExpenses, None, 3_000, 0),
        total(SystemAccount::IncomeTax, None, 30_000, 0),
    ];
    IncomeStatement::build(DateRange::new(from, to).unwrap(), &totals, 10_000).unwrap()
}

/// The Sankey of the Task 11 reference statement: 16 nodes in columns 0 to 5 and 14 links.
pub(super) fn reference_model() -> SankeyModel {
    from_statement(&reference_statement()).unwrap()
}

/// A crowded month after "Otros" grouping (owner decision D7-C): every category section shows
/// its full eight nodes, so columns 3 and 4 hold eleven nodes each, some of them tiny.
pub(super) fn crowded_model() -> SankeyModel {
    let from = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
    let to = NaiveDate::from_ymd_opt(2027, 3, 31).unwrap();
    let mut totals: Vec<AccountTotal> = (0..10)
        .map(|i| total(SystemAccount::Revenue, Some(0x501 + i), 0, 100_000))
        .collect();
    let cost = [
        300_000, 40_000, 35_000, 32_000, 31_000, 30_000, 30_000, 1_000, 1_000,
    ];
    totals.extend(
        cost.iter()
            .enumerate()
            .map(|(i, &v)| total(SystemAccount::CostOfSales, Some(0x601 + i as u128), v, 0)),
    );
    let opex = [
        150_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000, 500, 500,
    ];
    totals.extend(opex.iter().enumerate().map(|(i, &v)| {
        total(
            SystemAccount::OperatingExpenses,
            Some(0x701 + i as u128),
            v,
            0,
        )
    }));
    totals.extend([
        total(SystemAccount::Shrinkage, None, 5_000, 0),
        total(SystemAccount::Depreciation, None, 4_000, 0),
        total(SystemAccount::OtherExpenses, None, 3_000, 0),
        total(SystemAccount::FxLoss, None, 2_000, 0),
        total(SystemAccount::IncomeTax, None, 30_000, 0),
    ]);
    let statement = IncomeStatement::build(DateRange::new(from, to).unwrap(), &totals, 0).unwrap();
    from_statement(&statement).unwrap()
}

/// A model from `(column, value)` nodes and `(source, target, value)` links, every node with
/// its own id.
pub(super) fn model(nodes: &[(u8, i64)], links: &[(usize, usize, i64)]) -> SankeyModel {
    let model = SankeyModel {
        nodes: nodes
            .iter()
            .enumerate()
            .map(|(index, &(column, value))| {
                let id = SankeyNodeId::RevenueCategory(Some(Uuid::from_u128(index as u128 + 1)));
                SankeyNode {
                    id,
                    kind: id.kind(),
                    column,
                    value,
                }
            })
            .collect(),
        links: links
            .iter()
            .map(|&(source, target, value)| SankeyLink {
                source,
                target,
                value,
            })
            .collect(),
        groups: Vec::new(),
    };
    model.validate().unwrap();
    model
}

/// 1000 × 500 px, nodes 20 px wide and 10 px apart.
pub(super) fn small_options() -> LayoutOptions {
    LayoutOptions {
        width: 100_000,
        height: 50_000,
        node_width: 2_000,
        node_gap: 1_000,
        margin: 0,
        label_height: 2_800,
        label_gap: 600,
    }
}
