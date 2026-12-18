//! `/api/v1/reports`: the reports of spec §8.2, read-only and computed on request (D7-A). Any
//! signed-in user can read them.

use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use gridflow_core::sankey::{SankeyModel, SankeyNodeKind, from_statement};
use gridflow_core::{
    Currency, DateRange, IncomeStatement, IsrEstimate, LineKey, PeriodSpec, Section, TaxRegime,
    Trend, change_bp, trend,
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::AuthUser;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::reports::build::income::{income_statement as build_income, isr_config};
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::query::{self, ReportKind, ReportQuery, ResolvedQuery, resolve_spec};
use crate::reports::{CategoryNames, Note, line_label, node_label, period_label, regime_label};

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
    calendar: &gridflow_core::FiscalCalendar,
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
    // Settings and category names are configuration and display data, not accounting inputs, so
    // they are read through the store before the snapshot opens: no store method may be called
    // while a snapshot is open. Every amount comes from the snapshot alone.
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
    let previous_period = resolved
        .compare
        .previous()
        .then(|| comparison(&calendar, calendar.previous(&resolved.spec)))
        .transpose()?;
    let last_year_period = resolved
        .compare
        .last_year()
        .then(|| comparison(&calendar, calendar.same_period_last_year(&resolved.spec)))
        .transpose()?;

    let mut reader = state.store.read_snapshot().await?;
    let current = build_income(reader.as_mut(), &settings, resolved.range).await?;
    let mut previous = None;
    if let Some((spec, range)) = previous_period {
        previous = Some((
            spec,
            range,
            build_income(reader.as_mut(), &settings, range).await?,
        ));
    }
    let mut last_year = None;
    if let Some((spec, range)) = last_year_period {
        last_year = Some((
            spec,
            range,
            build_income(reader.as_mut(), &settings, range).await?,
        ));
    }
    drop(reader);

    let lang = resolved.lang;
    let context = Context {
        names: &names,
        lang,
    };
    let period = |spec: &PeriodSpec, range: DateRange| PeriodDto {
        from: range.from,
        to: range.to,
        label: period_label(spec, &calendar, range, lang),
    };
    let mut notes = Vec::new();
    if current.isr_estimate.is_some() {
        notes.push(Note::IsrEstimate);
        notes.push(Note::IsrRecordedInformative);
    }
    if isr_config(&settings).is_none() {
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
        period: period(&resolved.spec, resolved.range),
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
            period: period(spec, *range),
            statement: context.statement(s),
        }),
        last_year: last_year.as_ref().map(|(spec, range, s)| ComparisonDto {
            period: period(spec, *range),
            statement: context.statement(s),
        }),
        sankey,
        notes: notes.iter().map(|note| note.key().to_owned()).collect(),
    };
    Ok(Json(report))
}

fn currency_code(currency: Currency) -> String {
    currency.code().to_owned()
}
