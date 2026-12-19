use std::cmp::Reverse;
use std::collections::HashSet;

use uuid::Uuid;

use crate::{CoreError, IncomeStatement, LineKey, Section};

/// What a Sankey node stands for. [`SankeyNodeId::key`] gives its stable string form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SankeyNodeId {
    /// A revenue category; `None` is the revenue posted without a category.
    RevenueCategory(Option<Uuid>),
    /// "Otros": the small revenue categories folded together (owner decision D7-C).
    OtherRevenueCategories,
    Revenue,
    OtherIncome,
    NetLoss,
    CostOfSales,
    GrossProfit,
    /// A cost-of-sales category; `None` is the cost posted without a category.
    CostCategory(Option<Uuid>),
    /// "Otros": the small cost-of-sales categories folded together (owner decision D7-C).
    OtherCostCategories,
    Shrinkage,
    OperatingExpenses,
    OperatingProfit,
    /// An operating-expense category; `None` is the expense posted without a category.
    OpexCategory(Option<Uuid>),
    /// "Otros": the small operating-expense categories folded together (owner decision D7-C).
    OtherOpexCategories,
    Depreciation,
    ProfitBeforeTax,
    OtherExpenses,
    IncomeTax,
    EstimatedIncomeTax,
    NetProfit,
}

/// Builds a category node from its category id.
type MakeCategory = fn(Option<Uuid>) -> SankeyNodeId;

const REVENUE_CATEGORY: &str = "revenue_category:";
const COST_CATEGORY: &str = "cost_category:";
const OPEX_CATEGORY: &str = "opex_category:";

/// The suffix of the "Otros" node of a section, e.g. `"opex_category:others"`.
const OTHERS: &str = "others";

fn category_key(prefix: &str, id: Option<Uuid>) -> String {
    match id {
        Some(id) => format!("{prefix}{}", id.hyphenated()),
        None => format!("{prefix}none"),
    }
}

impl SankeyNodeId {
    /// The stable string form, e.g. `"revenue"`, `"revenue_category:<uuid>"` (lowercase,
    /// hyphenated), `"revenue_category:none"` or `"revenue_category:others"`. Never change an
    /// existing value.
    pub fn key(&self) -> String {
        let fixed = match self {
            SankeyNodeId::RevenueCategory(id) => return category_key(REVENUE_CATEGORY, *id),
            SankeyNodeId::CostCategory(id) => return category_key(COST_CATEGORY, *id),
            SankeyNodeId::OpexCategory(id) => return category_key(OPEX_CATEGORY, *id),
            SankeyNodeId::OtherRevenueCategories => return format!("{REVENUE_CATEGORY}{OTHERS}"),
            SankeyNodeId::OtherCostCategories => return format!("{COST_CATEGORY}{OTHERS}"),
            SankeyNodeId::OtherOpexCategories => return format!("{OPEX_CATEGORY}{OTHERS}"),
            SankeyNodeId::Revenue => "revenue",
            SankeyNodeId::OtherIncome => "other_income",
            SankeyNodeId::NetLoss => "net_loss",
            SankeyNodeId::CostOfSales => "cost_of_sales",
            SankeyNodeId::GrossProfit => "gross_profit",
            SankeyNodeId::Shrinkage => "shrinkage",
            SankeyNodeId::OperatingExpenses => "operating_expenses",
            SankeyNodeId::OperatingProfit => "operating_profit",
            SankeyNodeId::Depreciation => "depreciation",
            SankeyNodeId::ProfitBeforeTax => "profit_before_tax",
            SankeyNodeId::OtherExpenses => "other_expenses",
            SankeyNodeId::IncomeTax => "income_tax",
            SankeyNodeId::EstimatedIncomeTax => "estimated_income_tax",
            SankeyNodeId::NetProfit => "net_profit",
        };
        fixed.to_owned()
    }

    /// The inverse of [`SankeyNodeId::key`]: only the exact forms it produces are accepted.
    pub fn from_key(key: &str) -> Option<SankeyNodeId> {
        let categories: [(&str, MakeCategory, SankeyNodeId); 3] = [
            (
                REVENUE_CATEGORY,
                SankeyNodeId::RevenueCategory,
                SankeyNodeId::OtherRevenueCategories,
            ),
            (
                COST_CATEGORY,
                SankeyNodeId::CostCategory,
                SankeyNodeId::OtherCostCategories,
            ),
            (
                OPEX_CATEGORY,
                SankeyNodeId::OpexCategory,
                SankeyNodeId::OtherOpexCategories,
            ),
        ];
        for (prefix, make, others) in categories {
            if let Some(rest) = key.strip_prefix(prefix) {
                let id = match rest {
                    OTHERS => return Some(others),
                    "none" => None,
                    _ => Some(Uuid::parse_str(rest).ok()?),
                };
                let parsed = make(id);
                return (parsed.key() == key).then_some(parsed);
            }
        }
        let parsed = match key {
            "revenue" => SankeyNodeId::Revenue,
            "other_income" => SankeyNodeId::OtherIncome,
            "net_loss" => SankeyNodeId::NetLoss,
            "cost_of_sales" => SankeyNodeId::CostOfSales,
            "gross_profit" => SankeyNodeId::GrossProfit,
            "shrinkage" => SankeyNodeId::Shrinkage,
            "operating_expenses" => SankeyNodeId::OperatingExpenses,
            "operating_profit" => SankeyNodeId::OperatingProfit,
            "depreciation" => SankeyNodeId::Depreciation,
            "profit_before_tax" => SankeyNodeId::ProfitBeforeTax,
            "other_expenses" => SankeyNodeId::OtherExpenses,
            "income_tax" => SankeyNodeId::IncomeTax,
            "estimated_income_tax" => SankeyNodeId::EstimatedIncomeTax,
            "net_profit" => SankeyNodeId::NetProfit,
            _ => return None,
        };
        Some(parsed)
    }

    /// Whether the node is a breakdown line of a section (a category, an "Otros", Mermas or
    /// Depreciación) rather than a total or a result. A crowded Sankey gives up the labels of
    /// breakdown lines before those of totals.
    pub fn is_breakdown(&self) -> bool {
        matches!(
            self,
            SankeyNodeId::RevenueCategory(_)
                | SankeyNodeId::OtherRevenueCategories
                | SankeyNodeId::CostCategory(_)
                | SankeyNodeId::OtherCostCategories
                | SankeyNodeId::Shrinkage
                | SankeyNodeId::OpexCategory(_)
                | SankeyNodeId::OtherOpexCategories
                | SankeyNodeId::Depreciation
        )
    }

    /// What the node means, which fixes its colour.
    pub fn kind(&self) -> SankeyNodeKind {
        match self {
            SankeyNodeId::RevenueCategory(_)
            | SankeyNodeId::OtherRevenueCategories
            | SankeyNodeId::Revenue
            | SankeyNodeId::OtherIncome => SankeyNodeKind::Revenue,
            SankeyNodeId::NetLoss => SankeyNodeKind::Loss,
            SankeyNodeId::CostOfSales
            | SankeyNodeId::CostCategory(_)
            | SankeyNodeId::OtherCostCategories
            | SankeyNodeId::Shrinkage
            | SankeyNodeId::OperatingExpenses
            | SankeyNodeId::OpexCategory(_)
            | SankeyNodeId::OtherOpexCategories
            | SankeyNodeId::Depreciation
            | SankeyNodeId::OtherExpenses => SankeyNodeKind::Cost,
            SankeyNodeId::GrossProfit
            | SankeyNodeId::OperatingProfit
            | SankeyNodeId::ProfitBeforeTax
            | SankeyNodeId::NetProfit => SankeyNodeKind::Profit,
            SankeyNodeId::IncomeTax | SankeyNodeId::EstimatedIncomeTax => SankeyNodeKind::Tax,
        }
    }

    /// The column the node is drawn in, 0 (revenue categories) to 5 (tax and net profit).
    pub fn column(&self) -> u8 {
        match self {
            SankeyNodeId::RevenueCategory(_) | SankeyNodeId::OtherRevenueCategories => 0,
            SankeyNodeId::Revenue | SankeyNodeId::OtherIncome | SankeyNodeId::NetLoss => 1,
            SankeyNodeId::CostOfSales | SankeyNodeId::GrossProfit => 2,
            SankeyNodeId::CostCategory(_)
            | SankeyNodeId::OtherCostCategories
            | SankeyNodeId::Shrinkage
            | SankeyNodeId::OperatingExpenses
            | SankeyNodeId::OperatingProfit => 3,
            SankeyNodeId::OpexCategory(_)
            | SankeyNodeId::OtherOpexCategories
            | SankeyNodeId::Depreciation
            | SankeyNodeId::OtherExpenses
            | SankeyNodeId::ProfitBeforeTax => 4,
            SankeyNodeId::IncomeTax
            | SankeyNodeId::EstimatedIncomeTax
            | SankeyNodeId::NetProfit => 5,
        }
    }
}

/// The meaning of a node, which fixes its colour (spec §8.4): revenue is neutral, cost, tax and
/// loss are red, profit is green.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SankeyNodeKind {
    Revenue,
    Cost,
    Profit,
    Loss,
    Tax,
}

/// A node and its value in minor units of the base currency, always positive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyNode {
    pub id: SankeyNodeId,
    pub kind: SankeyNodeKind,
    pub column: u8,
    pub value: i64,
}

/// A flow between two nodes, by their index in [`SankeyModel::nodes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyLink {
    pub source: usize,
    pub target: usize,
    pub value: i64,
}

/// The categories an "Otros" node stands for, so that hovering it can name each one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyGroup {
    /// The index of the "Otros" node in [`SankeyModel::nodes`].
    pub node: usize,
    /// The folded categories and their values, in descending value (ties in line order). They
    /// add up to the node's value.
    pub members: Vec<(SankeyNodeId, i64)>,
}

/// The nodes (ordered by column, then top to bottom) and links of the income-statement Sankey,
/// and the categories behind each "Otros" node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SankeyModel {
    pub nodes: Vec<SankeyNode>,
    pub links: Vec<SankeyLink>,
    pub groups: Vec<SankeyGroup>,
}

/// How small categories are folded into "Otros" (owner decision D7-C). See
/// [`from_statement_grouped`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupingOptions {
    /// A category below this share of the period's revenue, in basis points, is folded.
    pub min_share_bp: u32,
    /// The most category nodes a section shows, "Otros" included.
    pub max_per_section: usize,
    /// "Otros" is only made when it gathers at least this many categories.
    pub min_members: usize,
}

impl Default for GroupingOptions {
    /// 3 % of revenue, at most 8 nodes per section, "Otros" with at least 2 categories.
    fn default() -> Self {
        GroupingOptions {
            min_share_bp: 300,
            max_per_section: 8,
            min_members: 2,
        }
    }
}

fn add(total: &mut i64, value: i64) -> Result<(), CoreError> {
    *total = total.checked_add(value).ok_or(CoreError::Overflow)?;
    Ok(())
}

impl SankeyModel {
    /// How many nodes the most crowded column has (0 for a model with no nodes). A column of
    /// more than [`super::LayoutOptions::max_column_nodes`] nodes cannot be laid out.
    pub fn largest_column(&self) -> usize {
        let mut counts = [0usize; 256];
        for node in &self.nodes {
            counts[usize::from(node.column)] += 1;
        }
        counts.into_iter().max().unwrap_or(0)
    }

    /// Checks that the model can be drawn: node ids are unique, every node and link value is
    /// positive, links point at existing nodes and flow from a lower column to a higher one, and
    /// a node's inflow and outflow, when it has them, both equal its value (so inflow equals
    /// outflow for every node that has both).
    ///
    /// A broken model is [`CoreError::InvalidAmount`]; a sum that does not fit in an `i64` is
    /// [`CoreError::Overflow`].
    pub fn validate(&self) -> Result<(), CoreError> {
        let mut ids = HashSet::new();
        for node in &self.nodes {
            if node.value <= 0 || !ids.insert(node.id) {
                return Err(CoreError::InvalidAmount);
            }
        }
        let mut inflow = vec![None::<i64>; self.nodes.len()];
        let mut outflow = vec![None::<i64>; self.nodes.len()];
        for link in &self.links {
            let (Some(source), Some(target)) =
                (self.nodes.get(link.source), self.nodes.get(link.target))
            else {
                return Err(CoreError::InvalidAmount);
            };
            if link.value <= 0 || source.column >= target.column {
                return Err(CoreError::InvalidAmount);
            }
            add(outflow[link.source].get_or_insert(0), link.value)?;
            add(inflow[link.target].get_or_insert(0), link.value)?;
        }
        for (node, (inflow, outflow)) in self.nodes.iter().zip(inflow.iter().zip(&outflow)) {
            for flow in [inflow, outflow].into_iter().flatten() {
                if *flow != node.value {
                    return Err(CoreError::InvalidAmount);
                }
            }
        }
        Ok(())
    }
}

/// Where a stage's money comes from. A stage must spend all of an inflow; a pool (Otros ingresos
/// or Pérdida neta) only funds what the inflows cannot cover, and keeps the rest.
struct Source {
    id: SankeyNodeId,
    remaining: i64,
    pool: bool,
}

/// The flows found so far, by node id.
#[derive(Default)]
struct Flows(Vec<(SankeyNodeId, SankeyNodeId, i64)>);

impl Flows {
    /// Funds `targets` from `sources`, in order: the targets in descending value (ties keep the
    /// given order), each one taking from the first sources with money left. Zero targets are
    /// skipped. A target that cannot be fully funded, or an inflow that is not fully spent, means
    /// the statement does not add up: [`CoreError::InvalidAmount`].
    fn fund(
        &mut self,
        sources: &mut [Source],
        targets: &[(SankeyNodeId, i64)],
    ) -> Result<(), CoreError> {
        let mut targets: Vec<(SankeyNodeId, i64)> =
            targets.iter().copied().filter(|(_, v)| *v > 0).collect();
        targets.sort_by_key(|(_, value)| Reverse(*value));
        for (target, value) in targets {
            let mut need = value;
            for source in sources.iter_mut() {
                if need == 0 {
                    break;
                }
                let take = need.min(source.remaining);
                if take > 0 {
                    self.0.push((source.id, target, take));
                    source.remaining -= take;
                    need -= take;
                }
            }
            if need != 0 {
                return Err(CoreError::InvalidAmount);
            }
        }
        if sources.iter().any(|s| !s.pool && s.remaining != 0) {
            return Err(CoreError::InvalidAmount);
        }
        Ok(())
    }

    /// One flow from `parent` to each child.
    fn split(&mut self, parent: SankeyNodeId, children: &[(SankeyNodeId, i64)]) {
        self.0.extend(
            children
                .iter()
                .map(|(child, value)| (parent, *child, *value)),
        );
    }
}

/// The category nodes of a section, in line order (descending amount, then key), zero lines
/// left out.
///
/// The breakdown is all or nothing: when a line is negative (a category whose entries were
/// mostly reversed), cannot be mapped to a node, repeats a node, or the lines do not add up to
/// the section total, the section gets no child nodes and only its total is drawn. A negative
/// child cannot be drawn as a flow, and leaving it out would make the children add up to more
/// than their parent.
fn breakdown(
    section: &Section,
    child: fn(LineKey) -> Option<SankeyNodeId>,
) -> Result<Vec<(SankeyNodeId, i64)>, CoreError> {
    let mut children = Vec::new();
    let mut seen = HashSet::new();
    let mut sum = 0i64;
    for line in &section.lines {
        add(&mut sum, line.amount)?;
        if line.amount == 0 {
            continue;
        }
        match child(line.key) {
            Some(id) if line.amount > 0 && seen.insert(id) => children.push((id, line.amount)),
            _ => return Ok(Vec::new()),
        }
    }
    if sum != section.total {
        return Ok(Vec::new());
    }
    Ok(children)
}

/// A line that is never folded into "Otros" (Mermas, Depreciación) and does not count toward
/// [`GroupingOptions::max_per_section`].
fn is_fixed_line(id: SankeyNodeId) -> bool {
    matches!(id, SankeyNodeId::Shrinkage | SankeyNodeId::Depreciation)
}

/// The nodes of a section after grouping, and what its "Otros" node holds when one is made.
type Grouped = (Vec<(SankeyNodeId, i64)>, Option<Vec<(SankeyNodeId, i64)>>);

/// Folds the small categories of one section into its "Otros" node `others` (see
/// [`from_statement_grouped`]). Returns the section's nodes, with "Otros" last when it is made,
/// and the folded members in descending value. `base` is the amount the share is measured
/// against.
fn group(
    children: Vec<(SankeyNodeId, i64)>,
    others: SankeyNodeId,
    base: i64,
    options: &GroupingOptions,
) -> Result<Grouped, CoreError> {
    let threshold = i128::from(options.min_share_bp) * i128::from(base);
    let categories: Vec<usize> = (0..children.len())
        .filter(|&index| !is_fixed_line(children[index].0))
        .collect();
    let mut folded: Vec<bool> = categories
        .iter()
        .map(|&index| i128::from(children[index].1) * 10_000 < threshold)
        .collect();
    // Children come in line order (descending value), so the smallest kept one is the last.
    loop {
        let count = folded.iter().filter(|f| **f).count();
        let shown = if count >= options.min_members {
            categories.len() - count + 1
        } else {
            categories.len()
        };
        if shown <= options.max_per_section {
            break;
        }
        match folded.iter().rposition(|f| !*f) {
            Some(smallest) => folded[smallest] = true,
            None => break,
        }
    }
    if folded.iter().filter(|f| **f).count() < options.min_members.max(1) {
        return Ok((children, None));
    }
    let mut members = Vec::new();
    let mut kept = Vec::new();
    let mut total = 0i64;
    let mut position = 0;
    for (index, child) in children.into_iter().enumerate() {
        if categories.get(position) == Some(&index) {
            let fold = folded[position];
            position += 1;
            if fold {
                add(&mut total, child.1)?;
                members.push(child);
                continue;
            }
        }
        kept.push(child);
    }
    members.sort_by_key(|(_, value)| Reverse(*value));
    kept.push((others, total));
    Ok((kept, Some(members)))
}

fn revenue_child(key: LineKey) -> Option<SankeyNodeId> {
    match key {
        LineKey::Category(id) => Some(SankeyNodeId::RevenueCategory(Some(id))),
        LineKey::Uncategorized => Some(SankeyNodeId::RevenueCategory(None)),
        _ => None,
    }
}

fn cost_child(key: LineKey) -> Option<SankeyNodeId> {
    match key {
        LineKey::Category(id) => Some(SankeyNodeId::CostCategory(Some(id))),
        LineKey::Uncategorized => Some(SankeyNodeId::CostCategory(None)),
        LineKey::Shrinkage => Some(SankeyNodeId::Shrinkage),
        _ => None,
    }
}

fn opex_child(key: LineKey) -> Option<SankeyNodeId> {
    match key {
        LineKey::Category(id) => Some(SankeyNodeId::OpexCategory(Some(id))),
        LineKey::Uncategorized => Some(SankeyNodeId::OpexCategory(None)),
        LineKey::Depreciation => Some(SankeyNodeId::Depreciation),
        _ => None,
    }
}

/// Builds the Sankey of an income statement (spec §7.4).
///
/// Columns: 0 revenue categories; 1 Ingresos, Otros ingresos, Pérdida neta; 2 Costo de ventas,
/// Utilidad bruta; 3 cost categories and Mermas, Gastos de operación, Utilidad de operación;
/// 4 operating-expense categories and Depreciación, Otros gastos, Utilidad antes de impuestos;
/// 5 ISR or ISR estimado, Utilidad neta. Nodes are in that order.
///
/// Funding stages, in order, each one's outflows in descending value:
/// - A: Ingresos → {Costo de ventas, Utilidad bruta}.
/// - B: Utilidad bruta → {Gastos de operación, Utilidad de operación}.
/// - C1: Utilidad de operación + Otros ingresos → {Otros gastos, Utilidad antes de impuestos}.
/// - C2: Utilidad antes de impuestos → {ISR or ISR estimado, Utilidad neta}. The estimate is
///   used when the statement has one, otherwise the recorded ISR (owner decision D3-A).
///
/// When a stage's inflow is short, the shortfall is funded first by what Otros ingresos has
/// left, then by Pérdida neta, whose value is `max(0, -net_profit)`. Each node carries its
/// statement amount, so a label never shows two numbers; zero nodes and links are left out. See
/// `breakdown` for the category nodes.
///
/// A negative section total (revenue, cost of sales, operating expenses, other income, other
/// expenses or the applied ISR) cannot be drawn as a flow and is [`CoreError::InvalidAmount`], as
/// is a statement whose totals do not add up. An empty statement gives an empty model.
///
/// Small categories are folded into "Otros" with the owner's rules (D7-C, see
/// [`GroupingOptions::default`] and [`from_statement_grouped`]).
pub fn from_statement(s: &IncomeStatement) -> Result<SankeyModel, CoreError> {
    from_statement_grouped(s, &GroupingOptions::default())
}

/// [`from_statement`] with explicit grouping rules.
///
/// In each section with category nodes (revenue, cost of sales, operating expenses), a category
/// is a candidate for "Otros" when `amount × 10 000 < min_share_bp × revenue` (with a revenue of
/// zero or less, the section's own total is used). If the section would still show more than
/// `max_per_section` category nodes, "Otros" counted as one, the smallest categories are added
/// until `max_per_section − 1` remain. The candidates are folded only when there are at least
/// `min_members` of them; otherwise every category keeps its node. Mermas and Depreciación are
/// never folded and do not count toward `max_per_section`. "Otros" goes last in its section,
/// and [`SankeyModel::groups`] lists what each one holds.
pub fn from_statement_grouped(
    s: &IncomeStatement,
    options: &GroupingOptions,
) -> Result<SankeyModel, CoreError> {
    let (tax_id, tax) = match &s.isr_estimate {
        Some(estimate) => (SankeyNodeId::EstimatedIncomeTax, estimate.amount),
        None => (SankeyNodeId::IncomeTax, s.income_tax_recorded.total),
    };
    let revenue = s.revenue.total;
    let cost = s.cost_of_sales.total;
    let opex = s.operating_expenses.total;
    let other_income = s.other_income.total;
    let other_expenses = s.other_expenses.total;
    if [revenue, cost, opex, other_income, other_expenses, tax]
        .iter()
        .any(|v| *v < 0)
    {
        return Err(CoreError::InvalidAmount);
    }
    let gross_profit = s.gross_profit.max(0);
    let operating_profit = s.operating_profit.max(0);
    let profit_before_tax = s.profit_before_tax.max(0);
    let net_profit = s.net_profit.max(0);
    let net_loss = s
        .net_profit
        .checked_neg()
        .ok_or(CoreError::Overflow)?
        .max(0);

    let base = |section: i64| if revenue > 0 { revenue } else { section };
    let mut groups = Vec::new();
    let mut grouped = |children, others, section_total| -> Result<_, CoreError> {
        let (children, members) = group(children, others, base(section_total), options)?;
        if let Some(members) = members {
            groups.push((others, members));
        }
        Ok(children)
    };
    let revenue_children = grouped(
        breakdown(&s.revenue, revenue_child)?,
        SankeyNodeId::OtherRevenueCategories,
        revenue,
    )?;
    let cost_children = grouped(
        breakdown(&s.cost_of_sales, cost_child)?,
        SankeyNodeId::OtherCostCategories,
        cost,
    )?;
    let opex_children = grouped(
        breakdown(&s.operating_expenses, opex_child)?,
        SankeyNodeId::OtherOpexCategories,
        opex,
    )?;

    let mut flows = Flows::default();
    flows.0.extend(
        revenue_children
            .iter()
            .map(|(child, value)| (*child, SankeyNodeId::Revenue, *value)),
    );
    let mut other_income_left = other_income;
    let mut net_loss_left = net_loss;
    let stages = [
        (
            vec![(SankeyNodeId::Revenue, revenue)],
            [
                (SankeyNodeId::CostOfSales, cost),
                (SankeyNodeId::GrossProfit, gross_profit),
            ],
            Some((SankeyNodeId::CostOfSales, &cost_children)),
        ),
        (
            vec![(SankeyNodeId::GrossProfit, gross_profit)],
            [
                (SankeyNodeId::OperatingExpenses, opex),
                (SankeyNodeId::OperatingProfit, operating_profit),
            ],
            Some((SankeyNodeId::OperatingExpenses, &opex_children)),
        ),
        (
            vec![(SankeyNodeId::OperatingProfit, operating_profit)],
            [
                (SankeyNodeId::OtherExpenses, other_expenses),
                (SankeyNodeId::ProfitBeforeTax, profit_before_tax),
            ],
            None,
        ),
        (
            vec![(SankeyNodeId::ProfitBeforeTax, profit_before_tax)],
            [(tax_id, tax), (SankeyNodeId::NetProfit, net_profit)],
            None,
        ),
    ];
    for (index, (inflows, targets, children)) in stages.into_iter().enumerate() {
        let mut sources: Vec<Source> = inflows
            .into_iter()
            .map(|(id, remaining)| Source {
                id,
                remaining,
                pool: false,
            })
            .collect();
        // Stage C1 spends all that is left of Otros ingresos; earlier stages only draw on it.
        let other_income_is_inflow = index == 2;
        sources.push(Source {
            id: SankeyNodeId::OtherIncome,
            remaining: other_income_left,
            pool: !other_income_is_inflow,
        });
        sources.push(Source {
            id: SankeyNodeId::NetLoss,
            remaining: net_loss_left,
            pool: true,
        });
        flows.fund(&mut sources, &targets)?;
        other_income_left = sources[sources.len() - 2].remaining;
        net_loss_left = sources[sources.len() - 1].remaining;
        if let Some((parent, children)) = children {
            flows.split(parent, children);
        }
    }
    if other_income_left != 0 || net_loss_left != 0 {
        return Err(CoreError::InvalidAmount);
    }

    let mut candidates = revenue_children.clone();
    candidates.extend([
        (SankeyNodeId::Revenue, revenue),
        (SankeyNodeId::OtherIncome, other_income),
        (SankeyNodeId::NetLoss, net_loss),
        (SankeyNodeId::CostOfSales, cost),
        (SankeyNodeId::GrossProfit, gross_profit),
    ]);
    candidates.extend(cost_children.iter().copied());
    candidates.extend([
        (SankeyNodeId::OperatingExpenses, opex),
        (SankeyNodeId::OperatingProfit, operating_profit),
    ]);
    candidates.extend(opex_children.iter().copied());
    candidates.extend([
        (SankeyNodeId::OtherExpenses, other_expenses),
        (SankeyNodeId::ProfitBeforeTax, profit_before_tax),
        (tax_id, tax),
        (SankeyNodeId::NetProfit, net_profit),
    ]);
    let nodes: Vec<SankeyNode> = candidates
        .into_iter()
        .filter(|(_, value)| *value > 0)
        .map(|(id, value)| SankeyNode {
            id,
            kind: id.kind(),
            column: id.column(),
            value,
        })
        .collect();
    let index_of = |id: SankeyNodeId| {
        nodes
            .iter()
            .position(|node| node.id == id)
            .ok_or(CoreError::InvalidAmount)
    };
    let links = flows
        .0
        .iter()
        .map(|(source, target, value)| {
            Ok(SankeyLink {
                source: index_of(*source)?,
                target: index_of(*target)?,
                value: *value,
            })
        })
        .collect::<Result<Vec<_>, CoreError>>()?;
    let groups = groups
        .into_iter()
        .map(|(others, members)| {
            Ok(SankeyGroup {
                node: index_of(others)?,
                members,
            })
        })
        .collect::<Result<Vec<_>, CoreError>>()?;
    let model = SankeyModel {
        nodes,
        links,
        groups,
    };
    model.validate()?;
    Ok(model)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::sankey::fixtures::model;
    use crate::{
        AccountRef, AccountTotal, DateRange, IsrBasis, IsrConfig, SystemAccount, TaxRegime,
        estimate_isr,
    };

    use SankeyNodeId as N;

    const CAT_A: u128 = 0xa;
    const CAT_B: u128 = 0xb;
    const CAT_COST: u128 = 0xc;
    const CAT_RENT: u128 = 0xd;

    fn id(n: u128) -> Option<Uuid> {
        Some(Uuid::from_u128(n))
    }

    fn range() -> DateRange {
        let from = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2027, 3, 31).unwrap();
        DateRange::new(from, to).unwrap()
    }

    fn debit(account: SystemAccount, category: Option<u128>, amount: i64) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: category.map(Uuid::from_u128),
            debit: amount,
            credit: 0,
        }
    }

    fn credit(account: SystemAccount, category: Option<u128>, amount: i64) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: category.map(Uuid::from_u128),
            debit: 0,
            credit: amount,
        }
    }

    fn statement(totals: &[AccountTotal], unposted_depreciation: i64) -> IncomeStatement {
        IncomeStatement::build(range(), totals, unposted_depreciation).unwrap()
    }

    /// The Task 11 reference statement.
    fn reference() -> IncomeStatement {
        statement(
            &[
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
            ],
            10_000,
        )
    }

    fn net_loss_statement() -> IncomeStatement {
        statement(
            &[
                credit(SystemAccount::Revenue, Some(CAT_A), 100_000),
                debit(SystemAccount::CostOfSales, None, 50_000),
                debit(SystemAccount::OperatingExpenses, Some(CAT_RENT), 150_000),
                credit(SystemAccount::OtherIncome, None, 30_000),
                debit(SystemAccount::OtherExpenses, None, 10_000),
            ],
            0,
        )
    }

    fn gross_loss_statement() -> IncomeStatement {
        statement(
            &[
                credit(SystemAccount::Revenue, Some(CAT_A), 100_000),
                debit(SystemAccount::CostOfSales, None, 150_000),
            ],
            0,
        )
    }

    fn tax_shortfall_statement() -> IncomeStatement {
        statement(
            &[
                credit(SystemAccount::Revenue, None, 100_000),
                debit(SystemAccount::OperatingExpenses, None, 90_000),
                debit(SystemAccount::IncomeTax, None, 30_000),
            ],
            0,
        )
    }

    fn other_income_covers_statement() -> IncomeStatement {
        statement(
            &[
                credit(SystemAccount::Revenue, None, 100_000),
                debit(SystemAccount::CostOfSales, None, 50_000),
                debit(SystemAccount::OperatingExpenses, None, 70_000),
                credit(SystemAccount::OtherIncome, None, 50_000),
                debit(SystemAccount::OtherExpenses, None, 10_000),
            ],
            0,
        )
    }

    fn with_estimate() -> IncomeStatement {
        let mut s = reference();
        let config = IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(3_000),
            basis: Some(IsrBasis::OperatingProfit),
        };
        let estimate = estimate_isr(&config, s.revenue.total, s.operating_profit, &[]).unwrap();
        s.apply_isr(Some(estimate)).unwrap();
        s
    }

    fn all_statements() -> Vec<IncomeStatement> {
        vec![
            reference(),
            with_estimate(),
            net_loss_statement(),
            gross_loss_statement(),
            tax_shortfall_statement(),
            other_income_covers_statement(),
        ]
    }

    fn nodes(m: &SankeyModel) -> Vec<(SankeyNodeId, u8, i64)> {
        m.nodes.iter().map(|n| (n.id, n.column, n.value)).collect()
    }

    fn links(m: &SankeyModel) -> Vec<(SankeyNodeId, SankeyNodeId, i64)> {
        m.links
            .iter()
            .map(|l| (m.nodes[l.source].id, m.nodes[l.target].id, l.value))
            .collect()
    }

    fn value(m: &SankeyModel, node: SankeyNodeId) -> Option<i64> {
        m.nodes.iter().find(|n| n.id == node).map(|n| n.value)
    }

    fn flow(m: &SankeyModel, from: SankeyNodeId, to: SankeyNodeId) -> Option<i64> {
        links(m)
            .into_iter()
            .find(|(s, t, _)| *s == from && *t == to)
            .map(|(_, _, v)| v)
    }

    #[test]
    fn profitable_statement_flows() {
        let m = from_statement(&reference()).unwrap();
        m.validate().unwrap();
        assert_eq!(
            nodes(&m),
            vec![
                (N::RevenueCategory(id(CAT_A)), 0, 700_000),
                (N::RevenueCategory(id(CAT_B)), 0, 300_000),
                (N::Revenue, 1, 1_000_000),
                (N::OtherIncome, 1, 5_000),
                (N::CostOfSales, 2, 420_000),
                (N::GrossProfit, 2, 580_000),
                (N::CostCategory(id(CAT_COST)), 3, 400_000),
                (N::Shrinkage, 3, 20_000),
                (N::OperatingExpenses, 3, 210_000),
                (N::OperatingProfit, 3, 370_000),
                (N::OpexCategory(id(CAT_RENT)), 4, 150_000),
                (N::Depreciation, 4, 60_000),
                (N::OtherExpenses, 4, 5_000),
                (N::ProfitBeforeTax, 4, 370_000),
                (N::IncomeTax, 5, 30_000),
                (N::NetProfit, 5, 340_000),
            ]
        );
        assert_eq!(
            links(&m),
            vec![
                (N::RevenueCategory(id(CAT_A)), N::Revenue, 700_000),
                (N::RevenueCategory(id(CAT_B)), N::Revenue, 300_000),
                (N::Revenue, N::GrossProfit, 580_000),
                (N::Revenue, N::CostOfSales, 420_000),
                (N::CostOfSales, N::CostCategory(id(CAT_COST)), 400_000),
                (N::CostOfSales, N::Shrinkage, 20_000),
                (N::GrossProfit, N::OperatingProfit, 370_000),
                (N::GrossProfit, N::OperatingExpenses, 210_000),
                (N::OperatingExpenses, N::OpexCategory(id(CAT_RENT)), 150_000),
                (N::OperatingExpenses, N::Depreciation, 60_000),
                (N::OperatingProfit, N::ProfitBeforeTax, 370_000),
                (N::OtherIncome, N::OtherExpenses, 5_000),
                (N::ProfitBeforeTax, N::NetProfit, 340_000),
                (N::ProfitBeforeTax, N::IncomeTax, 30_000),
            ]
        );
        assert_eq!(value(&m, N::NetLoss), None);
        assert_eq!(value(&m, N::EstimatedIncomeTax), None);
    }

    #[test]
    fn estimate_replaces_the_recorded_tax_node() {
        let m = from_statement(&with_estimate()).unwrap();
        m.validate().unwrap();
        assert_eq!(value(&m, N::EstimatedIncomeTax), Some(111_000));
        assert_eq!(value(&m, N::IncomeTax), None);
        assert_eq!(value(&m, N::ProfitBeforeTax), Some(370_000));
        assert_eq!(value(&m, N::NetProfit), Some(259_000));
        assert_eq!(
            flow(&m, N::ProfitBeforeTax, N::EstimatedIncomeTax),
            Some(111_000)
        );
    }

    #[test]
    fn loss_node_equals_net_loss() {
        let s = net_loss_statement();
        assert_eq!(s.net_profit, -80_000);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(value(&m, N::NetLoss), Some(80_000));
        assert_eq!(flow(&m, N::OtherIncome, N::OperatingExpenses), Some(30_000));
        assert_eq!(flow(&m, N::NetLoss, N::OperatingExpenses), Some(70_000));
        assert_eq!(flow(&m, N::GrossProfit, N::OperatingExpenses), Some(50_000));
        assert_eq!(flow(&m, N::NetLoss, N::OtherExpenses), Some(10_000));
        for absent in [
            N::NetProfit,
            N::OperatingProfit,
            N::ProfitBeforeTax,
            N::IncomeTax,
        ] {
            assert_eq!(value(&m, absent), None, "{absent:?}");
        }
        assert_eq!(
            nodes(&m),
            vec![
                (N::RevenueCategory(id(CAT_A)), 0, 100_000),
                (N::Revenue, 1, 100_000),
                (N::OtherIncome, 1, 30_000),
                (N::NetLoss, 1, 80_000),
                (N::CostOfSales, 2, 50_000),
                (N::GrossProfit, 2, 50_000),
                (N::CostCategory(None), 3, 50_000),
                (N::OperatingExpenses, 3, 150_000),
                (N::OpexCategory(id(CAT_RENT)), 4, 150_000),
                (N::OtherExpenses, 4, 10_000),
            ]
        );
    }

    #[test]
    fn gross_loss() {
        let m = from_statement(&gross_loss_statement()).unwrap();
        m.validate().unwrap();
        assert_eq!(value(&m, N::GrossProfit), None);
        assert_eq!(value(&m, N::NetLoss), Some(50_000));
        assert_eq!(flow(&m, N::Revenue, N::CostOfSales), Some(100_000));
        assert_eq!(flow(&m, N::NetLoss, N::CostOfSales), Some(50_000));
        assert_eq!(value(&m, N::CostOfSales), Some(150_000));
    }

    #[test]
    fn net_loss_funds_a_tax_larger_than_the_profit_before_tax() {
        let m = from_statement(&tax_shortfall_statement()).unwrap();
        m.validate().unwrap();
        assert_eq!(value(&m, N::ProfitBeforeTax), Some(10_000));
        assert_eq!(flow(&m, N::ProfitBeforeTax, N::IncomeTax), Some(10_000));
        assert_eq!(flow(&m, N::NetLoss, N::IncomeTax), Some(20_000));
        assert_eq!(value(&m, N::NetProfit), None);
    }

    #[test]
    fn other_income_covers_an_operating_loss() {
        let s = other_income_covers_statement();
        assert_eq!(s.operating_profit, -20_000);
        assert_eq!(s.net_profit, 20_000);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(value(&m, N::NetLoss), None);
        assert_eq!(value(&m, N::OperatingProfit), None);
        assert_eq!(
            links(&m)[4..],
            [
                (N::GrossProfit, N::OperatingExpenses, 50_000),
                (N::OtherIncome, N::OperatingExpenses, 20_000),
                (N::OperatingExpenses, N::OpexCategory(None), 70_000),
                (N::OtherIncome, N::ProfitBeforeTax, 20_000),
                (N::OtherIncome, N::OtherExpenses, 10_000),
                (N::ProfitBeforeTax, N::NetProfit, 20_000),
            ]
        );
    }

    #[test]
    fn empty_statement_is_empty_model() {
        let m = from_statement(&statement(&[], 0)).unwrap();
        assert_eq!(m, SankeyModel::default());
        m.validate().unwrap();
    }

    #[test]
    fn every_link_flows_left_to_right() {
        for s in all_statements() {
            let m = from_statement(&s).unwrap();
            m.validate().unwrap();
            assert!(!m.links.is_empty());
            for link in &m.links {
                assert!(
                    m.nodes[link.source].column < m.nodes[link.target].column,
                    "{link:?}"
                );
                assert!(link.value > 0);
            }
            assert_eq!(
                value(&m, N::NetLoss),
                (s.net_profit < 0).then(|| -s.net_profit)
            );
        }
    }

    #[test]
    fn same_input_same_model() {
        for s in all_statements() {
            assert_eq!(from_statement(&s).unwrap(), from_statement(&s).unwrap());
        }
    }

    #[test]
    fn a_negative_category_line_drops_that_breakdown_only() {
        let s = statement(
            &[
                credit(SystemAccount::Revenue, Some(CAT_A), 700_000),
                debit(SystemAccount::Revenue, Some(CAT_B), 40_000),
                debit(SystemAccount::CostOfSales, Some(CAT_COST), 100_000),
                credit(SystemAccount::Shrinkage, None, 5_000),
                debit(SystemAccount::OperatingExpenses, Some(CAT_RENT), 50_000),
                debit(SystemAccount::OperatingExpenses, None, 0),
            ],
            0,
        );
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(
            nodes(&m),
            vec![
                (N::Revenue, 1, 660_000),
                (N::CostOfSales, 2, 95_000),
                (N::GrossProfit, 2, 565_000),
                (N::OperatingExpenses, 3, 50_000),
                (N::OperatingProfit, 3, 515_000),
                (N::OpexCategory(id(CAT_RENT)), 4, 50_000),
                (N::ProfitBeforeTax, 4, 515_000),
                (N::NetProfit, 5, 515_000),
            ]
        );
        assert!(m.links.iter().all(|l| l.value > 0));
    }

    #[test]
    fn a_negative_section_total_is_invalid() {
        let refund_only = statement(&[credit(SystemAccount::OperatingExpenses, None, 500)], 0);
        assert_eq!(from_statement(&refund_only), Err(CoreError::InvalidAmount));
        let tax_refund = statement(
            &[
                credit(SystemAccount::Revenue, None, 1_000),
                credit(SystemAccount::IncomeTax, None, 100),
            ],
            0,
        );
        assert_eq!(from_statement(&tax_refund), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn an_inconsistent_statement_is_invalid() {
        let mut s = reference();
        s.gross_profit += 1;
        assert_eq!(from_statement(&s), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn node_ids_have_stable_keys() {
        let uuid = Uuid::from_u128(0xabc);
        let text = "00000000-0000-0000-0000-000000000abc";
        let cases = [
            (
                N::RevenueCategory(Some(uuid)),
                format!("revenue_category:{text}"),
            ),
            (N::RevenueCategory(None), "revenue_category:none".to_owned()),
            (N::Revenue, "revenue".to_owned()),
            (N::OtherIncome, "other_income".to_owned()),
            (N::NetLoss, "net_loss".to_owned()),
            (N::CostOfSales, "cost_of_sales".to_owned()),
            (N::GrossProfit, "gross_profit".to_owned()),
            (N::CostCategory(Some(uuid)), format!("cost_category:{text}")),
            (N::CostCategory(None), "cost_category:none".to_owned()),
            (N::Shrinkage, "shrinkage".to_owned()),
            (N::OperatingExpenses, "operating_expenses".to_owned()),
            (N::OperatingProfit, "operating_profit".to_owned()),
            (N::OpexCategory(Some(uuid)), format!("opex_category:{text}")),
            (N::OpexCategory(None), "opex_category:none".to_owned()),
            (N::Depreciation, "depreciation".to_owned()),
            (N::ProfitBeforeTax, "profit_before_tax".to_owned()),
            (N::OtherExpenses, "other_expenses".to_owned()),
            (N::IncomeTax, "income_tax".to_owned()),
            (N::EstimatedIncomeTax, "estimated_income_tax".to_owned()),
            (N::NetProfit, "net_profit".to_owned()),
        ];
        for (node, key) in cases {
            assert_eq!(node.key(), key);
            assert_eq!(N::from_key(&key), Some(node));
        }
        for bad in [
            "",
            "Revenue",
            "revenue_category",
            "revenue_category:",
            "revenue_category:None",
            "revenue_category:00000000-0000-0000-0000-000000000ABC",
            "cost_category:00000000000000000000000000000abc",
            "opex_category:not-a-uuid",
            "category:00000000-0000-0000-0000-000000000abc",
        ] {
            assert_eq!(N::from_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn kinds_follow_the_meaning_of_the_node() {
        let m = from_statement(&net_loss_statement()).unwrap();
        let kind = |node| m.nodes.iter().find(|n| n.id == node).unwrap().kind;
        assert_eq!(kind(N::Revenue), SankeyNodeKind::Revenue);
        assert_eq!(kind(N::RevenueCategory(id(CAT_A))), SankeyNodeKind::Revenue);
        assert_eq!(kind(N::OtherIncome), SankeyNodeKind::Revenue);
        assert_eq!(kind(N::NetLoss), SankeyNodeKind::Loss);
        assert_eq!(kind(N::CostOfSales), SankeyNodeKind::Cost);
        assert_eq!(kind(N::OtherExpenses), SankeyNodeKind::Cost);
        assert_eq!(kind(N::GrossProfit), SankeyNodeKind::Profit);
        let m = from_statement(&reference()).unwrap();
        let kind = |node| m.nodes.iter().find(|n| n.id == node).unwrap().kind;
        assert_eq!(kind(N::IncomeTax), SankeyNodeKind::Tax);
        assert_eq!(kind(N::NetProfit), SankeyNodeKind::Profit);
        assert_eq!(kind(N::Shrinkage), SankeyNodeKind::Cost);
        assert_eq!(kind(N::Depreciation), SankeyNodeKind::Cost);
    }

    fn node(id: SankeyNodeId, column: u8, value: i64) -> SankeyNode {
        SankeyNode {
            id,
            kind: SankeyNodeKind::Revenue,
            column,
            value,
        }
    }

    fn two_nodes(a: i64, b: i64, link: i64) -> SankeyModel {
        SankeyModel {
            nodes: vec![node(N::Revenue, 1, a), node(N::GrossProfit, 2, b)],
            links: vec![SankeyLink {
                source: 0,
                target: 1,
                value: link,
            }],
            groups: Vec::new(),
        }
    }

    #[test]
    fn validate_rejects_broken_models() {
        two_nodes(10, 10, 10).validate().unwrap();
        let bad = [
            two_nodes(0, 0, 0),
            two_nodes(-5, -5, -5),
            two_nodes(10, 10, 9),
            two_nodes(10, 9, 10),
            SankeyModel {
                nodes: vec![node(N::Revenue, 2, 10), node(N::GrossProfit, 2, 10)],
                links: vec![SankeyLink {
                    source: 0,
                    target: 1,
                    value: 10,
                }],
                groups: Vec::new(),
            },
            SankeyModel {
                nodes: vec![node(N::Revenue, 1, 10)],
                links: vec![SankeyLink {
                    source: 0,
                    target: 1,
                    value: 10,
                }],
                groups: Vec::new(),
            },
            SankeyModel {
                nodes: vec![node(N::Revenue, 1, 10), node(N::Revenue, 2, 10)],
                links: vec![SankeyLink {
                    source: 0,
                    target: 1,
                    value: 10,
                }],
                groups: Vec::new(),
            },
        ];
        for model in bad {
            assert_eq!(model.validate(), Err(CoreError::InvalidAmount), "{model:?}");
        }
    }

    fn opex_statement(revenue: i64, opex: &[(u128, i64)], depreciation: i64) -> IncomeStatement {
        let mut totals = vec![credit(SystemAccount::Revenue, Some(CAT_A), revenue)];
        totals.extend(
            opex.iter()
                .map(|(cat, amount)| debit(SystemAccount::OperatingExpenses, Some(*cat), *amount)),
        );
        if depreciation > 0 {
            totals.push(debit(SystemAccount::Depreciation, None, depreciation));
        }
        statement(&totals, 0)
    }

    fn is_opex_child(id: SankeyNodeId) -> bool {
        matches!(
            id,
            N::OpexCategory(_) | N::OtherOpexCategories | N::Depreciation
        )
    }

    fn is_cost_child(id: SankeyNodeId) -> bool {
        matches!(
            id,
            N::CostCategory(_) | N::OtherCostCategories | N::Shrinkage
        )
    }

    fn is_revenue_child(id: SankeyNodeId) -> bool {
        matches!(id, N::RevenueCategory(_) | N::OtherRevenueCategories)
    }

    fn children(m: &SankeyModel, is_child: fn(SankeyNodeId) -> bool) -> Vec<(SankeyNodeId, i64)> {
        m.nodes
            .iter()
            .filter(|n| is_child(n.id))
            .map(|n| (n.id, n.value))
            .collect()
    }

    fn group_of(m: &SankeyModel, other: SankeyNodeId) -> &SankeyGroup {
        m.groups
            .iter()
            .find(|g| m.nodes[g.node].id == other)
            .unwrap()
    }

    #[test]
    fn small_categories_fold_into_others() {
        let s = opex_statement(
            100_000,
            &[
                (0x101, 40_000),
                (0x102, 20_000),
                (0x103, 2_000),
                (0x104, 1_000),
                (0x105, 500),
            ],
            0,
        );
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_opex_child),
            vec![
                (N::OpexCategory(id(0x101)), 40_000),
                (N::OpexCategory(id(0x102)), 20_000),
                (N::OtherOpexCategories, 3_500),
            ]
        );
        assert_eq!(m.groups.len(), 1);
        let group = group_of(&m, N::OtherOpexCategories);
        assert_eq!(m.nodes[group.node].value, 3_500);
        assert_eq!(
            group.members,
            vec![
                (N::OpexCategory(id(0x103)), 2_000),
                (N::OpexCategory(id(0x104)), 1_000),
                (N::OpexCategory(id(0x105)), 500),
            ]
        );
        assert_eq!(
            flow(&m, N::OperatingExpenses, N::OtherOpexCategories),
            Some(3_500)
        );
    }

    #[test]
    fn a_single_small_category_stays_itself() {
        let s = opex_statement(
            100_000,
            &[(0x101, 40_000), (0x102, 20_000), (0x103, 2_000)],
            0,
        );
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_opex_child),
            vec![
                (N::OpexCategory(id(0x101)), 40_000),
                (N::OpexCategory(id(0x102)), 20_000),
                (N::OpexCategory(id(0x103)), 2_000),
            ]
        );
        assert!(m.groups.is_empty());
    }

    #[test]
    fn at_most_eight_nodes_per_section() {
        let opex: Vec<(u128, i64)> = (0..15).map(|i| (0x101 + i, 5_000)).collect();
        let s = opex_statement(100_000, &opex, 1_000);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        let mut expected: Vec<(SankeyNodeId, i64)> = (0..7)
            .map(|i| (N::OpexCategory(id(0x101 + i)), 5_000))
            .collect();
        expected.push((N::Depreciation, 1_000));
        expected.push((N::OtherOpexCategories, 40_000));
        assert_eq!(children(&m, is_opex_child), expected);
        let group = group_of(&m, N::OtherOpexCategories);
        assert_eq!(
            group.members,
            (7..15)
                .map(|i| (N::OpexCategory(id(0x101 + i)), 5_000))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn cap_counts_otros_as_a_node() {
        let mut opex: Vec<(u128, i64)> = (0..8).map(|i| (0x101 + i, 50_000)).collect();
        opex.extend([(0x201, 1_000), (0x202, 1_000)]);
        let s = opex_statement(1_000_000, &opex, 0);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        let nodes = children(&m, is_opex_child);
        assert_eq!(nodes.len(), 8);
        assert_eq!(nodes[7], (N::OtherOpexCategories, 52_000));
        assert_eq!(
            group_of(&m, N::OtherOpexCategories).members,
            vec![
                (N::OpexCategory(id(0x108)), 50_000),
                (N::OpexCategory(id(0x201)), 1_000),
                (N::OpexCategory(id(0x202)), 1_000),
            ]
        );
    }

    #[test]
    fn exactly_three_percent_keeps_its_node() {
        let s = opex_statement(
            100_000,
            &[(0x101, 3_000), (0x102, 2_999), (0x103, 2_999)],
            0,
        );
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_opex_child),
            vec![
                (N::OpexCategory(id(0x101)), 3_000),
                (N::OtherOpexCategories, 5_998),
            ]
        );
        assert_eq!(group_of(&m, N::OtherOpexCategories).members.len(), 2);
    }

    #[test]
    fn the_cap_alone_can_make_otros() {
        let opex: Vec<(u128, i64)> = (0..9).map(|i| (0x101 + i, 10_000)).collect();
        let s = opex_statement(100_000, &opex, 0);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        let mut expected: Vec<(SankeyNodeId, i64)> = (0..7)
            .map(|i| (N::OpexCategory(id(0x101 + i)), 10_000))
            .collect();
        expected.push((N::OtherOpexCategories, 20_000));
        assert_eq!(children(&m, is_opex_child), expected);
        assert_eq!(
            group_of(&m, N::OtherOpexCategories).members,
            vec![
                (N::OpexCategory(id(0x108)), 10_000),
                (N::OpexCategory(id(0x109)), 10_000),
            ]
        );
    }

    fn fixed_lines_statement() -> IncomeStatement {
        statement(
            &[
                credit(SystemAccount::Revenue, Some(CAT_A), 1_000_000),
                debit(SystemAccount::CostOfSales, Some(0x301), 500_000),
                debit(SystemAccount::CostOfSales, Some(0x302), 5_000),
                debit(SystemAccount::CostOfSales, Some(0x303), 4_000),
                debit(SystemAccount::Shrinkage, None, 1_000),
                debit(SystemAccount::OperatingExpenses, Some(0x101), 100_000),
                debit(SystemAccount::OperatingExpenses, Some(0x102), 3_000),
                debit(SystemAccount::OperatingExpenses, Some(0x103), 2_000),
                debit(SystemAccount::Depreciation, None, 1_000),
            ],
            0,
        )
    }

    #[test]
    fn fixed_lines_never_fold() {
        let m = from_statement(&fixed_lines_statement()).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_cost_child),
            vec![
                (N::CostCategory(id(0x301)), 500_000),
                (N::Shrinkage, 1_000),
                (N::OtherCostCategories, 9_000),
            ]
        );
        assert_eq!(
            children(&m, is_opex_child),
            vec![
                (N::OpexCategory(id(0x101)), 100_000),
                (N::Depreciation, 1_000),
                (N::OtherOpexCategories, 5_000),
            ]
        );

        let everything = GroupingOptions {
            min_share_bp: 10_000,
            max_per_section: 1,
            min_members: 2,
        };
        let m = from_statement_grouped(&fixed_lines_statement(), &everything).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_cost_child),
            vec![(N::Shrinkage, 1_000), (N::OtherCostCategories, 509_000)]
        );
        assert_eq!(
            children(&m, is_opex_child),
            vec![(N::Depreciation, 1_000), (N::OtherOpexCategories, 105_000)]
        );
        assert_eq!(group_of(&m, N::OtherCostCategories).members.len(), 3);
        assert_eq!(group_of(&m, N::OtherOpexCategories).members.len(), 3);
    }

    #[test]
    fn grouping_options_default_to_owner_decision_d7() {
        assert_eq!(
            GroupingOptions::default(),
            GroupingOptions {
                min_share_bp: 300,
                max_per_section: 8,
                min_members: 2,
            }
        );
        for s in all_statements() {
            assert_eq!(
                from_statement(&s).unwrap(),
                from_statement_grouped(&s, &GroupingOptions::default()).unwrap()
            );
        }
    }

    #[test]
    fn grouped_model_validates_and_keeps_totals() {
        let revenue: Vec<AccountTotal> = (0..12)
            .map(|i| credit(SystemAccount::Revenue, Some(0x401 + i), 1_000 + i as i64))
            .chain([credit(SystemAccount::Revenue, Some(CAT_B), 900_000)])
            .collect();
        let mut statements = all_statements();
        statements.extend([
            fixed_lines_statement(),
            statement(&revenue, 0),
            opex_statement(100_000, &[(0x101, 40_000), (0x102, 500), (0x103, 400)], 0),
        ]);
        for s in statements {
            let m = from_statement(&s).unwrap();
            m.validate().unwrap();
            for (is_child, total) in [
                (
                    is_revenue_child as fn(SankeyNodeId) -> bool,
                    s.revenue.total,
                ),
                (is_cost_child, s.cost_of_sales.total),
                (is_opex_child, s.operating_expenses.total),
            ] {
                let nodes = children(&m, is_child);
                if !nodes.is_empty() {
                    assert_eq!(nodes.iter().map(|(_, v)| v).sum::<i64>(), total);
                }
            }
            for group in &m.groups {
                assert!(group.members.len() >= 2);
                let sum: i64 = group.members.iter().map(|(_, v)| v).sum();
                assert_eq!(m.nodes[group.node].value, sum);
                assert!(group.members.windows(2).all(|w| w[0].1 >= w[1].1));
            }
        }
        let m = from_statement(&statement(&revenue, 0)).unwrap();
        assert_eq!(group_of(&m, N::OtherRevenueCategories).members.len(), 12);
        assert_eq!(
            flow(&m, N::OtherRevenueCategories, N::Revenue),
            Some(12_066)
        );
    }

    #[test]
    fn other_keys_round_trip() {
        let cases = [
            (
                N::OtherRevenueCategories,
                "revenue_category:others",
                SankeyNodeKind::Revenue,
                0,
            ),
            (
                N::OtherCostCategories,
                "cost_category:others",
                SankeyNodeKind::Cost,
                3,
            ),
            (
                N::OtherOpexCategories,
                "opex_category:others",
                SankeyNodeKind::Cost,
                4,
            ),
        ];
        for (node, key, kind, column) in cases {
            assert_eq!(node.key(), key);
            assert_eq!(N::from_key(key), Some(node));
            assert_eq!(node.kind(), kind);
            assert_eq!(node.column(), column);
        }
        for bad in ["revenue_category:Others", "opex_category:other", "others"] {
            assert_eq!(N::from_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn zero_revenue_uses_the_section_total() {
        let s = opex_statement(
            0,
            &[(0x101, 40_000), (0x102, 20_000), (0x103, 500), (0x104, 400)],
            0,
        );
        assert_eq!(s.revenue.total, 0);
        let m = from_statement(&s).unwrap();
        m.validate().unwrap();
        assert_eq!(
            children(&m, is_opex_child),
            vec![
                (N::OpexCategory(id(0x101)), 40_000),
                (N::OpexCategory(id(0x102)), 20_000),
                (N::OtherOpexCategories, 900),
            ]
        );
    }

    #[test]
    fn the_largest_column_is_counted() {
        assert_eq!(SankeyModel::default().largest_column(), 0);
        let m = model(
            &[(0, 5), (0, 5), (1, 10), (2, 10)],
            &[(0, 2, 5), (1, 2, 5), (2, 3, 10)],
        );
        assert_eq!(m.largest_column(), 2);
    }
}
