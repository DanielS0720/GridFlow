//! `/api/v1/reports`: the reports of spec §8.2, read-only and computed on request (D7-A). Any
//! signed-in user can read them.

use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::State;
use chrono::{Datelike, NaiveDate};
use gridflow_core::sankey::{SankeyModel, SankeyNodeKind, from_statement};
use gridflow_core::{
    Currency, DateRange, FiscalCalendar, IncomeStatement, IsrEstimate, LineKey, PeriodSpec,
    Quantity, Section, TaxRegime, Trend, change_bp, trend,
};
use gridflow_store::BusinessSettings;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::AuthUser;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::reports::build::expenses::{Compared, ExpenseLevel, breakdown as expense_breakdown};
use crate::reports::build::income::{income_statement as build_income, isr_config};
use crate::reports::build::sales::{SalesFigures, sales as build_sales};
use crate::reports::build::vat::{NetStatus, vat as build_vat, vat_flow};
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::query::{self, ReportKind, ReportQuery, ResolvedQuery, resolve_spec};
use crate::reports::{
    CategoryNames, Note, category_name, line_label, node_label, period_label, regime_label,
};

/// The dates a report covers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct PeriodDto {
    pub from: NaiveDate,
    /// Included.
    pub to: NaiveDate,
    /// A short name in the report's language, such as `marzo de 2027`, `Q1 2027` or
    /// `Fiscal year 2027`.
    #[schema(example = "marzo de 2027")]
    pub label: String,
}

/// One line of a statement section.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LineDto {
    /// `category:<uuid>`, `uncategorized`, `shrinkage`, `depreciation`, `fx_gain`, `fx_loss` or
    /// `other_uncategorized`.
    #[schema(value_type = String, example = "shrinkage")]
    pub key: LineKey,
    /// The category's own name, or the fixed text of the line in the report's language.
    #[schema(example = "Mermas")]
    pub label: String,
    /// In minor units of the base currency. Can be zero or negative when entries of the period
    /// were mostly reversed.
    pub amount: i64,
}

/// A group of lines and their total, lines by descending amount.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SectionDto {
    #[schema(example = "Costo de ventas")]
    pub label: String,
    pub lines: Vec<LineDto>,
    pub total: i64,
}

/// The ISR estimate of the period: informative, never posted, never a figure to file.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IsrEstimateDto {
    /// "ISR estimado" / "Estimated income tax".
    pub label: String,
    /// `resico_pf`, `actividad_empresarial`, `persona_moral_general` or `custom`.
    #[schema(value_type = String, example = "resico_pf")]
    pub regime: TaxRegime,
    /// The regime's name in the report's language.
    pub regime_label: String,
    /// What the estimate was computed on: the cash income of the months for RESICO, revenue or
    /// operating profit (a loss counts as 0) for the rate-based regimes.
    pub basis_amount: i64,
    /// The rate in basis points; `null` for RESICO, whose rate depends on each month.
    pub rate_bp: Option<u32>,
    pub amount: i64,
    /// Some month of a RESICO estimate was over the regime's last bracket.
    pub exceeds_resico_limit: bool,
}

/// The income statement (spec §7.4). Amounts are minor units of the base currency; costs are
/// positive, profits signed; margins are basis points of revenue, `null` when revenue is not
/// positive.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StatementDto {
    pub revenue: SectionDto,
    /// Cost of sales by category plus shrinkage.
    pub cost_of_sales: SectionDto,
    pub gross_profit: i64,
    /// Operating expenses by category plus depreciation (unposted months included).
    pub operating_expenses: SectionDto,
    pub operating_profit: i64,
    /// Other income by category plus exchange gains.
    pub other_income: SectionDto,
    /// Other expenses by category plus exchange losses.
    pub other_expenses: SectionDto,
    pub profit_before_tax: i64,
    /// The ISR posted in the period. Informative only while there is an estimate (D3-A).
    pub income_tax_recorded: SectionDto,
    /// `null` without a tax regime.
    pub isr_estimate: Option<IsrEstimateDto>,
    /// Profit before tax less the estimate when there is one, otherwise less the recorded ISR.
    pub net_profit: i64,
    /// The depreciation of months not closed yet that is included in operating expenses.
    pub unposted_depreciation: i64,
    pub gross_margin_bp: Option<i64>,
    pub operating_margin_bp: Option<i64>,
    pub net_margin_bp: Option<i64>,
}

/// The direction of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrendDto {
    Up,
    Down,
    Flat,
}

impl From<Trend> for TrendDto {
    fn from(trend: Trend) -> Self {
        match trend {
            Trend::Up => TrendDto::Up,
            Trend::Down => TrendDto::Down,
            Trend::Flat => TrendDto::Flat,
        }
    }
}

/// How a KPI compares with the same KPI of another period.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChangeDto {
    /// The KPI in the other period.
    pub amount: i64,
    /// The change in basis points of `|amount|` (`2500` = +25.0 %), `null` when `amount` is 0.
    pub change_bp: Option<i64>,
    /// `up`, `down` or `flat`, comparing the raw amounts. It can be `up` or `down` while
    /// `change_bp` rounds to 0.
    pub trend: TrendDto,
}

/// A headline figure (spec §8.2): revenue, gross profit, operating profit or net profit.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct KpiDto {
    /// `revenue`, `gross_profit`, `operating_profit` or `net_profit`.
    #[schema(example = "gross_profit")]
    pub key: String,
    pub label: String,
    pub amount: i64,
    /// The share of revenue in basis points; `null` for revenue itself and when revenue is not
    /// positive.
    pub margin_bp: Option<i64>,
    /// Against the previous period, when asked for.
    pub previous: Option<ChangeDto>,
    /// Against the same period a year earlier, when asked for.
    pub last_year: Option<ChangeDto>,
}

/// The statement of a comparison period.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ComparisonDto {
    pub period: PeriodDto,
    pub statement: StatementDto,
}

/// A Sankey node.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SankeyNodeDto {
    /// The node's stable key, such as `revenue` or `revenue_category:<uuid>`.
    #[schema(example = "gross_profit")]
    pub id: String,
    pub label: String,
    /// `revenue`, `cost`, `profit`, `loss` or `tax`: what fixes its colour.
    #[schema(example = "profit")]
    pub kind: String,
    /// 0 (revenue categories) to 5 (tax and net profit).
    pub column: u8,
    /// Always positive.
    pub value: i64,
}

/// A flow between two nodes, by their index in `nodes`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SankeyLinkDto {
    pub source: usize,
    pub target: usize,
    pub value: i64,
}

/// The income-statement Sankey. Empty when the period has no data, and when it cannot be drawn
/// (the note `sankey_unavailable`).
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct SankeyModelDto {
    pub nodes: Vec<SankeyNodeDto>,
    pub links: Vec<SankeyLinkDto>,
}

/// The income statement report.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IncomeStatementReport {
    pub period: PeriodDto,
    /// The base currency every amount is in.
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    pub statement: StatementDto,
    /// Revenue, gross profit, operating profit and net profit, in that order.
    pub kpis: Vec<KpiDto>,
    /// The previous period (`compare=previous` or `both`).
    pub previous: Option<ComparisonDto>,
    /// The same period a year earlier (`compare=last_year` or `both`).
    pub last_year: Option<ComparisonDto>,
    pub sankey: SankeyModelDto,
    /// Keys of the remarks that apply, in this order when present: `isr_estimate`,
    /// `isr_recorded_informative`, `isr_config_invalid`, `unposted_depreciation`,
    /// `sankey_unavailable`.
    pub notes: Vec<String>,
}

/// What the DTO builders need besides the statement.
struct Context<'a> {
    names: &'a CategoryNames,
    lang: Lang,
}

impl Context<'_> {
    fn section(&self, label: Label, section: &Section) -> SectionDto {
        SectionDto {
            label: text(self.lang, label).to_owned(),
            lines: section
                .lines
                .iter()
                .map(|line| LineDto {
                    key: line.key,
                    label: line_label(line.key, self.names, self.lang),
                    amount: line.amount,
                })
                .collect(),
            total: section.total,
        }
    }

    fn estimate(&self, estimate: &IsrEstimate) -> IsrEstimateDto {
        IsrEstimateDto {
            label: text(self.lang, Label::EstimatedIncomeTax).to_owned(),
            regime: estimate.regime,
            regime_label: text(self.lang, regime_label(estimate.regime)).to_owned(),
            basis_amount: estimate.basis_amount,
            rate_bp: estimate.rate_bp,
            amount: estimate.amount,
            exceeds_resico_limit: estimate.exceeds_resico_limit,
        }
    }

    fn statement(&self, s: &IncomeStatement) -> StatementDto {
        StatementDto {
            revenue: self.section(Label::Revenue, &s.revenue),
            cost_of_sales: self.section(Label::CostOfSales, &s.cost_of_sales),
            gross_profit: s.gross_profit,
            operating_expenses: self.section(Label::OperatingExpenses, &s.operating_expenses),
            operating_profit: s.operating_profit,
            other_income: self.section(Label::OtherIncome, &s.other_income),
            other_expenses: self.section(Label::OtherExpenses, &s.other_expenses),
            profit_before_tax: s.profit_before_tax,
            income_tax_recorded: self.section(Label::IncomeTaxRecorded, &s.income_tax_recorded),
            isr_estimate: s.isr_estimate.as_ref().map(|e| self.estimate(e)),
            net_profit: s.net_profit,
            unposted_depreciation: s.unposted_depreciation,
            gross_margin_bp: s.gross_margin_bp(),
            operating_margin_bp: s.operating_margin_bp(),
            net_margin_bp: s.net_margin_bp(),
        }
    }

    fn sankey(&self, model: &SankeyModel) -> SankeyModelDto {
        SankeyModelDto {
            nodes: model
                .nodes
                .iter()
                .map(|node| SankeyNodeDto {
                    id: node.id.key(),
                    label: node_label(node.id, self.names, self.lang),
                    kind: kind_key(node.kind).to_owned(),
                    column: node.column,
                    value: node.value,
                })
                .collect(),
            links: model
                .links
                .iter()
                .map(|link| SankeyLinkDto {
                    source: link.source,
                    target: link.target,
                    value: link.value,
                })
                .collect(),
        }
    }
}

fn kind_key(kind: SankeyNodeKind) -> &'static str {
    match kind {
        SankeyNodeKind::Revenue => "revenue",
        SankeyNodeKind::Cost => "cost",
        SankeyNodeKind::Profit => "profit",
        SankeyNodeKind::Loss => "loss",
        SankeyNodeKind::Tax => "tax",
    }
}

fn change(current: i64, other: i64) -> ChangeDto {
    ChangeDto {
        amount: other,
        change_bp: change_bp(current, other),
        trend: trend(current, other).into(),
    }
}

/// The four KPIs of `current`, each compared with the same KPI of the comparison statements.
fn kpis(
    lang: Lang,
    current: &IncomeStatement,
    previous: Option<&IncomeStatement>,
    last_year: Option<&IncomeStatement>,
) -> Vec<KpiDto> {
    type Pick = fn(&IncomeStatement) -> i64;
    type Margin = fn(&IncomeStatement) -> Option<i64>;
    let figures: [(&str, Label, Pick, Margin); 4] = [
        ("revenue", Label::Revenue, |s| s.revenue.total, |_| None),
        (
            "gross_profit",
            Label::GrossProfit,
            |s| s.gross_profit,
            IncomeStatement::gross_margin_bp,
        ),
        (
            "operating_profit",
            Label::OperatingProfit,
            |s| s.operating_profit,
            IncomeStatement::operating_margin_bp,
        ),
        (
            "net_profit",
            Label::NetProfit,
            |s| s.net_profit,
            IncomeStatement::net_margin_bp,
        ),
    ];
    figures
        .into_iter()
        .map(|(key, label, pick, margin)| {
            let amount = pick(current);
            KpiDto {
                key: key.to_owned(),
                label: text(lang, label).to_owned(),
                amount,
                margin_bp: margin(current),
                previous: previous.map(|other| change(amount, pick(other))),
                last_year: last_year.map(|other| change(amount, pick(other))),
            }
        })
        .collect()
}

/// A comparison period: its spec and its dates.
fn comparison(
    calendar: &FiscalCalendar,
    spec: PeriodSpec,
) -> Result<(PeriodSpec, DateRange), ApiError> {
    Ok((spec, resolve_spec(calendar, &spec)?))
}

/// The income statement of a period with its KPIs, comparatives and Sankey. Any signed-in user
/// can read it.
///
/// Every amount comes from the ledger of the period (spec §7.8) plus the depreciation of active
/// fixed assets for months not closed yet (note `unposted_depreciation`). With a tax regime, the
/// net profit subtracts the ISR estimate and the ISR recorded in the period is informative only
/// (owner decision D3-A; notes `isr_estimate` and `isr_recorded_informative`). An operation
/// cancelled in a later period counts on its own date and back on its cancellation's date, so
/// the report of a closed period never changes.
///
/// When a section total is negative (a period whose reversals outweigh its entries) the Sankey
/// cannot be drawn: `sankey` is empty and the note `sankey_unavailable` is added.
#[utoipa::path(
    get,
    path = "/reports/income-statement",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The income statement", body = IncomeStatementReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn income_statement(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Json<IncomeStatementReport>, ApiError> {
    let prepared = Prepared::new(&state, request).await?;
    let settings = &prepared.settings;

    let mut reader = state.store.read_snapshot().await?;
    let current = build_income(reader.as_mut(), settings, prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((spec, range)) = prepared.previous {
        previous = Some((
            spec,
            range,
            build_income(reader.as_mut(), settings, range).await?,
        ));
    }
    let mut last_year = None;
    if let Some((spec, range)) = prepared.last_year {
        last_year = Some((
            spec,
            range,
            build_income(reader.as_mut(), settings, range).await?,
        ));
    }
    drop(reader);

    let lang = prepared.resolved.lang;
    let context = Context {
        names: &prepared.names,
        lang,
    };
    let mut notes = Vec::new();
    if current.isr_estimate.is_some() {
        notes.push(Note::IsrEstimate);
        notes.push(Note::IsrRecordedInformative);
    }
    if isr_config(settings).is_none() {
        notes.push(Note::IsrConfigInvalid);
    }
    if current.unposted_depreciation > 0 {
        notes.push(Note::UnpostedDepreciation);
    }
    let sankey = match from_statement(&current) {
        Ok(model) => context.sankey(&model),
        Err(_) => {
            notes.push(Note::SankeyUnavailable);
            SankeyModelDto::default()
        }
    };
    let report = IncomeStatementReport {
        period: prepared.current_period(),
        currency: currency_code(settings.base_currency),
        lang,
        statement: context.statement(&current),
        kpis: kpis(
            lang,
            &current,
            previous.as_ref().map(|(_, _, s)| s),
            last_year.as_ref().map(|(_, _, s)| s),
        ),
        previous: previous.as_ref().map(|(spec, range, s)| ComparisonDto {
            period: prepared.period(spec, *range),
            statement: context.statement(s),
        }),
        last_year: last_year.as_ref().map(|(spec, range, s)| ComparisonDto {
            period: prepared.period(spec, *range),
            statement: context.statement(s),
        }),
        sankey,
        notes: notes_keys(&notes),
    };
    Ok(Json(report))
}

fn notes_keys(notes: &[Note]) -> Vec<String> {
    notes.iter().map(|note| note.key().to_owned()).collect()
}

/// What every report reads before its snapshot opens, and the periods it covers.
struct Prepared {
    settings: BusinessSettings,
    names: CategoryNames,
    resolved: ResolvedQuery,
    calendar: FiscalCalendar,
    previous: Option<(PeriodSpec, DateRange)>,
    last_year: Option<(PeriodSpec, DateRange)>,
}

impl Prepared {
    /// Settings and category names are configuration and display data, not accounting inputs,
    /// so they are read through the store before the snapshot opens: no store method may be
    /// called while a snapshot is open. Every amount comes from the snapshot alone.
    async fn new(state: &AppState, request: ReportQuery) -> Result<Prepared, ApiError> {
        let settings = state.store.settings().await?;
        let names: CategoryNames = state
            .store
            .list_categories()
            .await?
            .into_iter()
            .map(|category| (category.id, category.name))
            .collect();
        let resolved: ResolvedQuery =
            request.resolve(&settings, state.clock.today(), ReportKind::Flow)?;
        let calendar = query::calendar(&settings)?;
        let previous = resolved
            .compare
            .previous()
            .then(|| comparison(&calendar, calendar.previous(&resolved.spec)))
            .transpose()?;
        let last_year = resolved
            .compare
            .last_year()
            .then(|| comparison(&calendar, calendar.same_period_last_year(&resolved.spec)))
            .transpose()?;
        Ok(Prepared {
            settings,
            names,
            resolved,
            calendar,
            previous,
            last_year,
        })
    }

    fn period(&self, spec: &PeriodSpec, range: DateRange) -> PeriodDto {
        PeriodDto {
            from: range.from,
            to: range.to,
            label: period_label(spec, &self.calendar, range, self.resolved.lang),
        }
    }

    fn current_period(&self) -> PeriodDto {
        self.period(&self.resolved.spec, self.resolved.range)
    }

    fn previous_period(&self) -> Option<PeriodDto> {
        self.previous
            .as_ref()
            .map(|(spec, range)| self.period(spec, *range))
    }

    fn last_year_period(&self) -> Option<PeriodDto> {
        self.last_year
            .as_ref()
            .map(|(spec, range)| self.period(spec, *range))
    }

    fn currency(&self) -> String {
        currency_code(self.settings.base_currency)
    }
}

/// A line of the expense breakdown.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ExpenseLineDto {
    /// As on the income statement: `category:<uuid>`, `uncategorized`, `shrinkage`,
    /// `depreciation`, `fx_loss` or `other_uncategorized`.
    #[schema(value_type = String, example = "category:0190a8f2-0000-7000-8000-000000000001")]
    pub key: LineKey,
    /// The category's own name, or the fixed text of the line in the report's language.
    #[schema(example = "Renta")]
    pub label: String,
    /// In minor units of the base currency. 0 for a line that only a comparison period has.
    pub amount: i64,
    /// The share of the total expenses in basis points; `null` when that total is not positive.
    pub share_bp: Option<i64>,
    /// Against the previous period, when asked for.
    pub previous: Option<ChangeDto>,
    /// Against the same period a year earlier, when asked for.
    pub last_year: Option<ChangeDto>,
}

/// A level of the expense breakdown and its lines, by descending amount.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ExpenseLevelDto {
    /// `cost_of_sales`, `operating_expenses`, `other_expenses` or `income_tax`.
    #[schema(example = "operating_expenses")]
    pub key: String,
    #[schema(example = "Gastos de operación")]
    pub label: String,
    pub lines: Vec<ExpenseLineDto>,
    pub total: i64,
    /// The level's share of the total expenses in basis points; `null` when that total is not
    /// positive.
    pub share_bp: Option<i64>,
    pub previous: Option<ChangeDto>,
    pub last_year: Option<ChangeDto>,
}

/// The expense breakdown (spec §8.2): the expense sections of the income statement of the same
/// period, by level and line, with each line's share of the total expenses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ExpensesReport {
    pub period: PeriodDto,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// Cost of sales, operating expenses, other expenses and income tax, in that order.
    pub levels: Vec<ExpenseLevelDto>,
    /// The sum of the four levels.
    pub total: i64,
    pub previous: Option<ChangeDto>,
    pub last_year: Option<ChangeDto>,
    /// The previous period, when asked for.
    pub previous_period: Option<PeriodDto>,
    /// The same period a year earlier, when asked for.
    pub last_year_period: Option<PeriodDto>,
    /// Keys of the remarks that apply, in this order when present: `isr_recorded_informative`,
    /// `unposted_depreciation`.
    pub notes: Vec<String>,
}

fn level_label(level: ExpenseLevel) -> Label {
    match level {
        ExpenseLevel::CostOfSales => Label::CostOfSales,
        ExpenseLevel::OperatingExpenses => Label::OperatingExpenses,
        ExpenseLevel::OtherExpenses => Label::OtherExpenses,
        ExpenseLevel::IncomeTax => Label::IncomeTax,
    }
}

/// The amount's changes against the comparison amounts that were asked for.
fn changes(figures: &Compared) -> (Option<ChangeDto>, Option<ChangeDto>) {
    (
        figures.previous.map(|other| change(figures.amount, other)),
        figures.last_year.map(|other| change(figures.amount, other)),
    )
}

/// The expense breakdown of a period: cost of sales, operating expenses, other expenses and the
/// income tax recorded, by category or fixed line, each with its share of the total expenses and
/// its comparatives. Any signed-in user can read it.
///
/// It is built from the income statement of the same period, so the two always agree: the
/// depreciation includes the months not closed yet (note `unposted_depreciation`). The income
/// tax level is the ISR recorded in the period, an actual expense; while an ISR estimate is on,
/// the income statement shows it for information only (note `isr_recorded_informative`).
///
/// Shares are basis points of the total of the four levels, rounded half away from zero; the
/// largest line takes the remainder so the lines add up to exactly 10 000, and so do the levels.
/// When the total is not positive every share is `null`. A line that only a comparison period
/// has is listed with an amount of 0.
#[utoipa::path(
    get,
    path = "/reports/expenses",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The expense breakdown", body = ExpensesReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn expenses(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Json<ExpensesReport>, ApiError> {
    let prepared = Prepared::new(&state, request).await?;
    let settings = &prepared.settings;

    let mut reader = state.store.read_snapshot().await?;
    let current = build_income(reader.as_mut(), settings, prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(build_income(reader.as_mut(), settings, range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(build_income(reader.as_mut(), settings, range).await?);
    }
    drop(reader);

    let lang = prepared.resolved.lang;
    let breakdown = expense_breakdown(&current, previous.as_ref(), last_year.as_ref())?;
    let mut notes = Vec::new();
    if current.isr_estimate.is_some() {
        notes.push(Note::IsrRecordedInformative);
    }
    if current.unposted_depreciation > 0 {
        notes.push(Note::UnpostedDepreciation);
    }
    let levels = breakdown
        .levels
        .iter()
        .map(|level| {
            let (previous, last_year) = changes(&level.total);
            ExpenseLevelDto {
                key: level.level.key().to_owned(),
                label: text(lang, level_label(level.level)).to_owned(),
                lines: level
                    .lines
                    .iter()
                    .map(|line| {
                        let (previous, last_year) = changes(&line.figures);
                        ExpenseLineDto {
                            key: line.key,
                            label: line_label(line.key, &prepared.names, lang),
                            amount: line.figures.amount,
                            share_bp: line.figures.share_bp,
                            previous,
                            last_year,
                        }
                    })
                    .collect(),
                total: level.total.amount,
                share_bp: level.total.share_bp,
                previous,
                last_year,
            }
        })
        .collect();
    let (total_previous, total_last_year) = changes(&breakdown.total);
    Ok(Json(ExpensesReport {
        period: prepared.current_period(),
        currency: prepared.currency(),
        lang,
        levels,
        total: breakdown.total.amount,
        previous: total_previous,
        last_year: total_last_year,
        previous_period: prepared.previous_period(),
        last_year_period: prepared.last_year_period(),
        notes: notes_keys(&notes),
    }))
}

/// A row of the sales report: a revenue category or a product.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SalesRowDto {
    /// The category or product id; `null` for sales without one.
    pub id: Option<Uuid>,
    /// The user's own name, or "Sin categoría" / "Sin producto" without one.
    #[schema(example = "Cable")]
    pub name: String,
    /// Units sold less units returned, as a decimal string with up to 3 decimals. By category it
    /// adds up the units of every product in it.
    #[schema(value_type = String, example = "30")]
    pub quantity: Quantity,
    /// Sales less returns and discounts, without VAT, in minor units of the base currency.
    pub revenue: i64,
    /// The inventory cost of the units sold less that of the units returned.
    pub cost: i64,
    pub gross_profit: i64,
    /// Gross profit in basis points of revenue; `null` when revenue is not positive.
    pub margin_bp: Option<i64>,
    /// Revenue against the previous period, when asked for.
    pub previous: Option<ChangeDto>,
    /// Revenue against the same period a year earlier, when asked for.
    pub last_year: Option<ChangeDto>,
}

/// The totals of the sales report.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SalesTotalsDto {
    pub revenue: i64,
    pub cost: i64,
    pub gross_profit: i64,
    pub margin_bp: Option<i64>,
    /// Revenue against the previous period, when asked for.
    pub previous: Option<ChangeDto>,
    /// Revenue against the same period a year earlier, when asked for.
    pub last_year: Option<ChangeDto>,
}

/// Sales by revenue category and by product (spec §8.2). Rows are by descending revenue, then
/// by name.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SalesReport {
    pub period: PeriodDto,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    pub by_category: Vec<SalesRowDto>,
    pub by_product: Vec<SalesRowDto>,
    pub totals: SalesTotalsDto,
    /// The previous period, when asked for.
    pub previous_period: Option<PeriodDto>,
    /// The same period a year earlier, when asked for.
    pub last_year_period: Option<PeriodDto>,
}

type SalesGroups = BTreeMap<Option<Uuid>, SalesFigures>;

/// One row per id of `current` or of a comparison period (with zero figures when only a
/// comparison period has it).
fn sales_rows(
    current: &SalesGroups,
    previous: Option<&SalesGroups>,
    last_year: Option<&SalesGroups>,
    name: impl Fn(Option<Uuid>) -> String,
) -> Result<Vec<SalesRowDto>, ApiError> {
    let mut ids: Vec<Option<Uuid>> = current.keys().copied().collect();
    for other in [previous, last_year].into_iter().flatten() {
        ids.extend(other.keys().copied());
    }
    ids.sort();
    ids.dedup();
    let revenue_of = |groups: &SalesGroups, id: &Option<Uuid>| {
        groups.get(id).map_or(0, |figures| figures.revenue)
    };
    let mut rows = Vec::new();
    for id in ids {
        let figures = current.get(&id).copied().unwrap_or_default();
        rows.push(SalesRowDto {
            id,
            name: name(id),
            quantity: figures.quantity,
            revenue: figures.revenue,
            cost: figures.cost,
            gross_profit: figures.gross_profit()?,
            margin_bp: figures.margin_bp()?,
            previous: previous.map(|groups| change(figures.revenue, revenue_of(groups, &id))),
            last_year: last_year.map(|groups| change(figures.revenue, revenue_of(groups, &id))),
        });
    }
    rows.sort_by(|a, b| {
        b.revenue
            .cmp(&a.revenue)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(rows)
}

/// Sales by revenue category and by product, with quantities, revenue, cost and gross profit.
/// Any signed-in user can read it.
///
/// It reads the sale, customer return and sale discount lines of the period: a sale adds its
/// units, revenue (without VAT) and cost; a return takes them off; a discount takes off revenue
/// only. An operation cancelled in a later period counts on its own date and back on its
/// cancellation's date, as on the income statement, whose revenue the report's total always
/// equals. A row that only a comparison period has is listed with zero figures.
#[utoipa::path(
    get,
    path = "/reports/sales",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Sales by category and product", body = SalesReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn sales(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Json<SalesReport>, ApiError> {
    let prepared = Prepared::new(&state, request).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let products: HashMap<Uuid, String> = state
        .store
        .list_products()
        .await?
        .into_iter()
        .map(|product| (product.id, product.name))
        .collect();

    let mut reader = state.store.read_snapshot().await?;
    let current = build_sales(reader.as_mut(), prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(build_sales(reader.as_mut(), range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(build_sales(reader.as_mut(), range).await?);
    }
    drop(reader);

    let lang = prepared.resolved.lang;
    let by_category = sales_rows(
        &current.by_category,
        previous.as_ref().map(|s| &s.by_category),
        last_year.as_ref().map(|s| &s.by_category),
        |id| category_name(&prepared.names, id, lang),
    )?;
    let by_product = sales_rows(
        &current.by_product,
        previous.as_ref().map(|s| &s.by_product),
        last_year.as_ref().map(|s| &s.by_product),
        |id| {
            id.and_then(|id| products.get(&id).cloned())
                .unwrap_or_else(|| text(lang, Label::NoProduct).to_owned())
        },
    )?;
    let total = current.total;
    Ok(Json(SalesReport {
        period: prepared.current_period(),
        currency: prepared.currency(),
        lang,
        by_category,
        by_product,
        totals: SalesTotalsDto {
            revenue: total.revenue,
            cost: total.cost,
            gross_profit: total.gross_profit()?,
            margin_bp: total.margin_bp()?,
            previous: previous
                .as_ref()
                .map(|s| change(total.revenue, s.total.revenue)),
            last_year: last_year
                .as_ref()
                .map(|s| change(total.revenue, s.total.revenue)),
        },
        previous_period: prepared.previous_period(),
        last_year_period: prepared.last_year_period(),
    }))
}

/// The VAT of one calendar month of the period.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VatMonthDto {
    /// The month, clipped to the report's period.
    pub period: PeriodDto,
    pub output_collected: i64,
    pub input_paid: i64,
    pub net: i64,
    /// `payable`, `in_favour` or `zero`.
    #[schema(example = "payable")]
    pub net_status: String,
    /// "IVA a pagar", "IVA a favor" or "Sin saldo de IVA" in the report's language.
    #[schema(example = "IVA a pagar")]
    pub net_label: String,
}

/// VAT on a cash basis (spec §7.3): the VAT of sales counts when it is collected, the VAT of
/// purchases and expenses when it is paid. Amounts are minor units of the base currency.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VatReport {
    pub period: PeriodDto,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// The VAT of sales collected in the period (VAT output collected: credits less debits).
    pub output_collected: i64,
    /// The VAT of purchases and expenses paid in the period (VAT input paid: debits less
    /// credits).
    pub input_paid: i64,
    /// `output_collected - input_paid`: payable when positive, in favour when negative.
    pub net: i64,
    /// `payable`, `in_favour` or `zero`.
    #[schema(example = "payable")]
    pub net_status: String,
    /// "IVA a pagar", "IVA a favor" or "Sin saldo de IVA" in the report's language.
    #[schema(example = "IVA a pagar")]
    pub net_label: String,
    /// `net` against the previous period, when asked for.
    pub previous: Option<ChangeDto>,
    /// `net` against the same period a year earlier, when asked for.
    pub last_year: Option<ChangeDto>,
    /// Each calendar month of the period, clipped to it, oldest first.
    pub months: Vec<VatMonthDto>,
    /// The VAT of sales not collected yet at the period's end.
    pub output_pending: i64,
    /// The VAT of purchases and expenses not paid yet at the period's end.
    pub input_pending: i64,
    /// The previous period, when asked for.
    pub previous_period: Option<PeriodDto>,
    /// The same period a year earlier, when asked for.
    pub last_year_period: Option<PeriodDto>,
}

fn net_label(status: NetStatus) -> Label {
    match status {
        NetStatus::Payable => Label::VatPayable,
        NetStatus::InFavour => Label::VatInFavour,
        NetStatus::Zero => Label::VatZero,
    }
}

/// VAT collected and paid in a period, on a cash basis, month by month, with what is still
/// pending at its end. Any signed-in user can read it.
///
/// The VAT of a credit sale is pending until it is collected and counts in the month of each
/// collection, in proportion to it; the same goes for the VAT of purchases and expenses with each
/// payment. `net` is the VAT collected less the VAT paid: positive is payable ("IVA a pagar"),
/// negative is in favour ("IVA a favor"). Months are calendar months clipped to the period.
/// `output_pending` and `input_pending` are the VAT still pending at the period's end.
/// Comparatives are on `net`.
#[utoipa::path(
    get,
    path = "/reports/vat",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "VAT on a cash basis", body = VatReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn vat(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Json<VatReport>, ApiError> {
    let prepared = Prepared::new(&state, request).await?;

    let mut reader = state.store.read_snapshot().await?;
    let current = build_vat(reader.as_mut(), prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(vat_flow(reader.as_mut(), range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(vat_flow(reader.as_mut(), range).await?);
    }
    drop(reader);

    let lang = prepared.resolved.lang;
    let status = |net: i64| {
        let status = NetStatus::of(net);
        (
            status.key().to_owned(),
            text(lang, net_label(status)).to_owned(),
        )
    };
    let months = current
        .months
        .iter()
        .map(|(range, flow)| {
            let (net_status, net_label) = status(flow.net);
            let spec = PeriodSpec::Month {
                year: range.from.year(),
                month: range.from.month(),
            };
            VatMonthDto {
                period: prepared.period(&spec, *range),
                output_collected: flow.output_collected,
                input_paid: flow.input_paid,
                net: flow.net,
                net_status,
                net_label,
            }
        })
        .collect();
    let total = current.total;
    let (net_status, net_label) = status(total.net);
    Ok(Json(VatReport {
        period: prepared.current_period(),
        currency: prepared.currency(),
        lang,
        output_collected: total.output_collected,
        input_paid: total.input_paid,
        net: total.net,
        net_status,
        net_label,
        previous: previous.map(|other| change(total.net, other.net)),
        last_year: last_year.map(|other| change(total.net, other.net)),
        months,
        output_pending: current.output_pending,
        input_pending: current.input_pending,
        previous_period: prepared.previous_period(),
        last_year_period: prepared.last_year_period(),
    }))
}

fn currency_code(currency: Currency) -> String {
    currency.code().to_owned()
}
