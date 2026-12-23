//! `/api/v1/reports`: the reports of spec §8.2, read-only and computed on request (D7-A). Any
//! signed-in user can read them.

use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::State;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use chrono::{Datelike, NaiveDate};
use gridflow_core::sankey::{
    LayoutOptions, SankeyModel, SankeyNodeId, SankeyNodeKind, from_statement,
};
use gridflow_core::{
    Currency, DateRange, FiscalCalendar, IncomeStatement, IsrEstimate, LineKey, PeriodSpec,
    Quantity, Section, TaxRegime, Trend, change_bp, margin_bp, trend,
};
use gridflow_store::{BusinessSettings, OpenItemKind, ProductKind, ReportReader};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::AuthUser;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::reports::build::assets::{AssetState, fixed_assets as build_assets};
use crate::reports::build::expenses::{Compared, ExpenseLevel, breakdown as expense_breakdown};
use crate::reports::build::income::{income_statement as build_income, isr_config};
use crate::reports::build::inventory::{inventory as build_inventory, unit_cost, value_by_kind};
use crate::reports::build::money::{MOVEMENT_LIMIT, money_accounts as build_money};
use crate::reports::build::open_items::{Bucket, open_items as build_open_items};
use crate::reports::build::sales::{SalesFigures, sales as build_sales};
use crate::reports::build::vat::{NetStatus, vat as build_vat, vat_flow};
use crate::reports::format;
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::pdf::{
    KpiCard, KpiChange, MoneyRow, MoneyTable, PdfDocument, ReportFrame, RowKind, Template,
};
use crate::reports::png::svg_to_png;
use crate::reports::query::{
    self, ImageSize, ReportKind, ReportQuery, ResolvedQuery, SankeyPngQuery, SankeySvgQuery,
    resolve_spec,
};
use crate::reports::svg::{SankeyStyle, Unavailable, sankey_svg, sankey_unavailable_svg};
use crate::reports::{
    BrandColours, CategoryNames, Note, category_name, line_label, node_label, period_label,
    regime_label,
};

pub mod bundle;
mod pdfs;
pub mod views;

use pdfs::PdfPage;

/// The dates a report covers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SectionDto {
    #[schema(example = "Costo de ventas")]
    pub label: String,
    pub lines: Vec<LineDto>,
    pub total: i64,
}

/// The ISR estimate of the period: informative, never posted, never a figure to file.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComparisonDto {
    pub period: PeriodDto,
    pub statement: StatementDto,
}

/// A Sankey node.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SankeyLinkDto {
    pub source: usize,
    pub target: usize,
    pub value: i64,
}

/// A category folded into an "Otros" node.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SankeyGroupMemberDto {
    /// The category node's stable key, such as `opex_category:<uuid>`.
    #[schema(example = "opex_category:none")]
    pub id: String,
    pub label: String,
    /// Always positive.
    pub value: i64,
}

/// The categories behind an "Otros" node (`*_category:others`), for its hover text. The report
/// tables still list every category.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SankeyGroupDto {
    /// The index of the "Otros" node in `nodes`.
    pub node: usize,
    /// In descending value; they add up to the node's value.
    pub members: Vec<SankeyGroupMemberDto>,
}

/// The income-statement Sankey. Empty when the period has no data, and when it cannot be drawn
/// (the note `sankey_unavailable`). Small categories are folded into "Otros" nodes (owner
/// decision D7-C); `groups` lists what each one holds.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct SankeyModelDto {
    pub nodes: Vec<SankeyNodeDto>,
    pub links: Vec<SankeyLinkDto>,
    pub groups: Vec<SankeyGroupDto>,
}

/// The income statement report.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
                    label: node_label(model, node.id, self.names, self.lang),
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
            groups: model
                .groups
                .iter()
                .map(|group| SankeyGroupDto {
                    node: group.node,
                    members: group
                        .members
                        .iter()
                        .map(|(id, value)| SankeyGroupMemberDto {
                            id: id.key(),
                            label: node_label(model, *id, self.names, self.lang),
                            value: *value,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// The `kind` of a [`SankeyNodeDto`]: `revenue`, `cost`, `profit`, `loss` or `tax`.
pub fn kind_key(kind: SankeyNodeKind) -> &'static str {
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
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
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
) -> Result<NoStoreJson<IncomeStatementReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::Flow).await?;

    let mut reader = state.store.read_snapshot().await?;
    let built = income_report(reader.as_mut(), &prepared).await?;
    drop(reader);

    Ok(no_store(built.report))
}

/// The income statement report, and what its PDF needs besides.
struct IncomeBuilt {
    report: IncomeStatementReport,
    /// The statement of the report's own period, which the Sankey is drawn from.
    current: IncomeStatement,
    /// The remarks of `report.notes`.
    notes: Vec<Note>,
}

/// The income statement report of `prepared`, read through `reader`.
async fn income_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
) -> Result<IncomeBuilt, ApiError> {
    let settings = &prepared.settings;

    let current = build_income(reader, settings, prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((spec, range)) = prepared.previous {
        previous = Some((spec, range, build_income(reader, settings, range).await?));
    }
    let mut last_year = None;
    if let Some((spec, range)) = prepared.last_year {
        last_year = Some((spec, range, build_income(reader, settings, range).await?));
    }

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
    Ok(IncomeBuilt {
        report,
        current,
        notes,
    })
}

fn notes_keys(notes: &[Note]) -> Vec<String> {
    notes.iter().map(|note| note.key().to_owned()).collect()
}

/// The `Content-Type` of the Sankey SVG.
const SVG_TYPE: &str = "image/svg+xml; charset=utf-8";
/// The `Content-Type` of the Sankey PNG.
const PNG_TYPE: &str = "image/png";

/// A generated picture. Reports are computed on request (D7-A) and show the business's private
/// figures, so no cache may keep them (`no-store`); and nothing in the picture may be run or
/// loaded if a browser opens it on its own (`nosniff`, `default-src 'none'`).
fn image_response(content_type: &'static str, body: Vec<u8>) -> Response {
    (
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, "no-store"),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (CONTENT_SECURITY_POLICY, "default-src 'none'"),
        ],
        body,
    )
        .into_response()
}

/// A JSON report answer. Reports are computed on request (D7-A) and show the business's private
/// figures, so no cache may keep them (`Cache-Control: no-store`).
type NoStoreJson<T> = ([(HeaderName, &'static str); 1], Json<T>);

/// `body` as a [`NoStoreJson`] answer.
fn no_store<T>(body: T) -> NoStoreJson<T> {
    ([(CACHE_CONTROL, "no-store")], Json(body))
}

/// The Sankey of the income statement of a period as an SVG document, in the business's colours.
///
/// Only the period itself is read: the comparatives (`compare`) change nothing in a picture.
/// A period with no data gets the "no data" picture. A statement whose Sankey cannot be drawn
/// gets an "unavailable" picture that says why: either a section total is below zero (the note
/// `sankey_unavailable` of the income statement) or a column has more nodes than the height
/// leaves room for (too many categories; raise the height). Neither is an error. Any other
/// failure to lay the Sankey out, with a size that was checked before, is a fault of the server.
async fn sankey_document(
    state: &AppState,
    request: ReportQuery,
    size: ImageSize,
) -> Result<String, ApiError> {
    let prepared = Prepared::new(state, request, ReportKind::Flow).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let profile = state.store.business_profile().await?;
    let settings = &prepared.settings;

    let mut reader = state.store.read_snapshot().await?;
    let current = build_income(reader.as_mut(), settings, prepared.resolved.range).await?;
    drop(reader);

    let lang = prepared.resolved.lang;
    let style = SankeyStyle {
        brand: BrandColours::from_profile(&profile),
        lang,
        currency: settings.base_currency,
    };
    let options = size.layout();
    let model = match drawable_sankey(&current, &options) {
        Ok(model) => model,
        Err(why) => return sankey_unavailable_svg(why, &style, &options),
    };
    let names = |id: &SankeyNodeId| node_label(&model, *id, &prepared.names, lang);
    draw_sankey(&model, &names, &style, &options)
}

/// The Sankey model of `current` when it can be drawn on a canvas of `options`: not when a
/// section total is below zero, nor when a column has more nodes than the height holds (logged
/// at WARN, since only the size can fix it).
fn drawable_sankey(
    current: &IncomeStatement,
    options: &LayoutOptions,
) -> Result<SankeyModel, Unavailable> {
    let Ok(model) = from_statement(current) else {
        return Err(Unavailable::NegativeTotal);
    };
    let largest = model.largest_column();
    // Safety net: unreachable after the D7 "Otros" grouping caps every section.
    if largest > options.max_column_nodes() {
        tracing::warn!(
            nodes = model.nodes.len(),
            largest_column = largest,
            room = options.max_column_nodes(),
            width = options.width / 100,
            height = options.height / 100,
            "a column of the Sankey does not fit the height, leaving the diagram out"
        );
        return Err(Unavailable::TooManyCategories);
    }
    Ok(model)
}

/// Draws a model [`drawable_sankey`] accepted. Any failure to lay it out, with a size that was
/// checked before, is a fault of the server.
fn draw_sankey(
    model: &SankeyModel,
    names: &dyn Fn(&SankeyNodeId) -> String,
    style: &SankeyStyle,
    options: &LayoutOptions,
) -> Result<String, ApiError> {
    sankey_svg(model, names, style, options).map_err(|error| match error {
        ApiError::Validation(reason) => {
            ApiError::Backend(format!("the Sankey cannot be laid out: {reason}"))
        }
        other => other,
    })
}

/// The income-statement Sankey as an SVG picture. Any signed-in user can read it.
///
/// Takes the query of the income statement (`period`, `year`, `month`, `quarter`, `from`, `to`,
/// `lang`; `compare` is accepted and ignored) and the size of the canvas in px. The picture is
/// drawn in Inter with the business's brand colours; green is profit, red is cost, tax and loss.
/// Node names are the user's own category names, escaped.
///
/// A period with no data, and a period whose Sankey cannot be drawn, are not errors: the answer
/// is `200`. An empty period says "Sin datos para este periodo" / "No data for this period". A
/// Sankey that cannot be drawn, either because a section total is below zero (the note
/// `sankey_unavailable` of the income statement) or because the period has more nodes in a
/// column than the height holds (raise `height`), says which of the two it is.
///
/// The answer is generated on every request and is never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/income-statement/sankey.svg",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery, SankeySvgQuery),
    responses(
        (status = 200, description = "The Sankey as an SVG document", content(("image/svg+xml; charset=utf-8"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range or is longer than five years; the width or height is out of range; or a parameter is invalid or unknown, `as_of` and `scale` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn income_statement_sankey_svg(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
) -> Result<Response, ApiError> {
    let (request, sizes): (ReportQuery, SankeySvgQuery) =
        query::split(pairs, &["width", "height"])?;
    let size = sizes.size()?;
    let svg = sankey_document(&state, request, size).await?;
    Ok(image_response(SVG_TYPE, svg.into_bytes()))
}

/// The income-statement Sankey as a PNG picture. Any signed-in user can read it.
///
/// The same picture as the SVG, rasterised on the server with the bundled Inter font, on a white
/// background. The PNG is `width × scale` by `height × scale` pixels (1200 × 600 at scale 2, so
/// 2400 × 1200, by default) and may have at most 16 000 000 of them. See the SVG endpoint for
/// the query and for periods with no data.
///
/// The answer is generated on every request and is never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/income-statement/sankey.png",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery, SankeyPngQuery),
    responses(
        (status = 200, description = "The Sankey as a PNG image", content(("image/png"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range or is longer than five years; the width, height or scale is out of range or the PNG would have more than 16 000 000 pixels; or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn income_statement_sankey_png(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
) -> Result<Response, ApiError> {
    let (request, sizes): (ReportQuery, SankeyPngQuery) =
        query::split(pairs, &["width", "height", "scale"])?;
    let (size, scale) = sizes.size()?;
    let svg = sankey_document(&state, request, size).await?;
    let png = state.render.run(move || svg_to_png(&svg, scale)).await??;
    Ok(image_response(PNG_TYPE, png))
}

/// The `Content-Type` of a report PDF.
const PDF_TYPE: &str = "application/pdf";

/// The canvas of the Sankey in a PDF, in px: it is scaled to the width of the page, so a
/// smaller canvas than the image endpoints' default keeps its labels readable on paper.
const PDF_SANKEY: ImageSize = ImageSize {
    width: 960,
    height: 480,
};

/// A report PDF, offered as a download named `filename` (ASCII, built by the server). Like the
/// pictures it is never cached and never sniffed.
fn pdf_response(filename: &str, body: Vec<u8>) -> Result<Response, ApiError> {
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|_| ApiError::Backend(format!("PDF file name {filename:?}")))?;
    Ok((
        [
            (CONTENT_TYPE, HeaderValue::from_static(PDF_TYPE)),
            (CONTENT_DISPOSITION, disposition),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        ],
        body,
    )
        .into_response())
}

/// The file name of a report PDF: `stem`, then the period (`2027-03`, `2027-t1` / `2027-q1`,
/// `2027`, or `2027-01-01_2027-06-30` for a custom range), then `.pdf`.
fn pdf_filename(stem: &str, spec: &PeriodSpec, lang: Lang) -> String {
    let period = match (*spec, lang) {
        (PeriodSpec::Month { year, month }, _) => format!("{year:04}-{month:02}"),
        (PeriodSpec::Quarter { year, quarter }, Lang::Es) => format!("{year:04}-t{quarter}"),
        (PeriodSpec::Quarter { year, quarter }, Lang::En) => format!("{year:04}-q{quarter}"),
        (PeriodSpec::Year { year }, _) => format!("{year:04}"),
        (PeriodSpec::Custom(range), _) => format!("{}_{}", range.from, range.to),
    };
    format!("{stem}-{period}.pdf")
}

/// `label` with its first letter in lower case, for "vs. periodo anterior".
fn lower_first(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What a KPI is compared with: "vs. periodo anterior" / "vs. previous period".
fn against(lang: Lang, column: Label) -> String {
    format!("vs. {}", lower_first(text(lang, column)))
}

/// Which way a figure is better, which decides the colour of its changes in the PDF and in the
/// app's dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    /// Revenue and profits: a rise is green.
    Higher,
    /// Expenses: a rise is red.
    Lower,
    /// Figures such as the VAT balance or the inventory value: a change is grey either way.
    Neither,
}

/// A change in basis points as printed: one decimal, with its sign; `+` only when it does not
/// print as 0.0 %.
fn signed_percent(bp: i64) -> String {
    let printed = format::percent_bp(bp);
    if bp > 0 && printed != format::percent_bp(0) {
        format!("+{printed}")
    } else {
        printed
    }
}

/// A change as a table cell: the signed percentage, or "—" without a comparable amount.
fn change_cell(change: &ChangeDto) -> String {
    change
        .change_bp
        .map_or_else(|| "—".to_owned(), signed_percent)
}

/// A KPI change ready to print, coloured by which way the KPI is `better`. Only a change that
/// prints as a percentage other than 0.0 % gets an arrow: without a comparable amount
/// (`change_bp` is `null`) it reads "—" with no arrow, and a change that prints as 0.0 % (under
/// 5 basis points either way) is neutral even when the raw amounts differ.
pub fn kpi_change(change: &ChangeDto, against: String, better: Better) -> KpiChange {
    let (arrow, rise, printed) = match change.change_bp {
        None => ("", None, "—".to_owned()),
        Some(bp) if format::percent_bp(bp) == format::percent_bp(0) => {
            ("–", None, format::percent_bp(bp))
        }
        Some(bp) if bp > 0 && change.trend == TrendDto::Up => ("▲", Some(true), signed_percent(bp)),
        Some(bp) if bp < 0 && change.trend == TrendDto::Down => {
            ("▼", Some(false), signed_percent(bp))
        }
        Some(bp) => ("–", None, signed_percent(bp)),
    };
    let tone = match (rise, better) {
        (None, _) | (Some(_), Better::Neither) => "flat",
        (Some(true), Better::Higher) | (Some(false), Better::Lower) => "good",
        (Some(false), Better::Higher) | (Some(true), Better::Lower) => "bad",
    };
    KpiChange {
        arrow,
        change: printed,
        tone,
        against,
    }
}

/// The changes of a KPI against the comparison periods that were asked for.
fn kpi_changes(
    lang: Lang,
    previous: Option<&ChangeDto>,
    last_year: Option<&ChangeDto>,
    better: Better,
) -> Vec<KpiChange> {
    let mut changes = Vec::new();
    if let Some(change) = previous {
        changes.push(kpi_change(
            change,
            against(lang, Label::ColumnPrevious),
            better,
        ));
    }
    if let Some(change) = last_year {
        changes.push(kpi_change(
            change,
            against(lang, Label::ColumnLastYear),
            better,
        ));
    }
    changes
}

/// The KPI cards of the income statement, as its PDF and the app's report screen print them.
pub fn kpi_cards(report: &IncomeStatementReport, currency: Currency) -> Vec<KpiCard> {
    let lang = report.lang;
    report
        .kpis
        .iter()
        .map(|kpi| {
            let changes = kpi_changes(
                lang,
                kpi.previous.as_ref(),
                kpi.last_year.as_ref(),
                Better::Higher,
            );
            KpiCard {
                label: kpi.label.clone(),
                amount: format::money(kpi.amount, currency, lang),
                negative: kpi.amount < 0,
                margin: kpi.margin_bp.map(|bp| {
                    format!(
                        "{} {}",
                        text(lang, Label::ColumnMargin),
                        format::percent_bp(bp)
                    )
                }),
                changes,
            }
        })
        .collect()
}

/// Marks the ISR estimate and its note.
const ESTIMATE_MARK: &str = "*";
/// Marks the ISR recorded while an estimate is on, and its note.
const INFORMATIVE_MARK: &str = "†";

/// Builds the rows of the income statement table: the current period, its share of revenue,
/// then each comparison period. A line that only a comparison period has is listed too, with
/// 0 in the current period, so every column adds up.
struct StatementTable<'a> {
    current: &'a StatementDto,
    others: Vec<&'a StatementDto>,
    currency: Currency,
    lang: Lang,
    rows: Vec<MoneyRow>,
}

impl StatementTable<'_> {
    fn money(&self, amount: i64) -> String {
        format::money(amount, self.currency, self.lang)
    }

    /// The printed values of a row whose amount in each statement `pick` gives (`None`: the
    /// statement does not have it).
    fn values(&self, pick: &dyn Fn(&StatementDto) -> Option<i64>) -> Vec<String> {
        let current = pick(self.current);
        let share = current
            .and_then(|amount| margin_bp(amount, self.current.revenue.total))
            .map_or_else(|| "—".to_owned(), format::percent_bp);
        let mut values = vec![
            current.map_or_else(|| "—".to_owned(), |amount| self.money(amount)),
            share,
        ];
        for other in &self.others {
            values.push(pick(other).map_or_else(|| "—".to_owned(), |amount| self.money(amount)));
        }
        values
    }

    fn row(&mut self, kind: RowKind, label: String, pick: &dyn Fn(&StatementDto) -> Option<i64>) {
        let values = self.values(pick);
        self.rows.push(MoneyRow {
            kind,
            label,
            values,
        });
    }

    /// Whether any statement has lines or a total in the section.
    fn has(&self, section: fn(&StatementDto) -> &SectionDto) -> bool {
        std::iter::once(self.current)
            .chain(self.others.iter().copied())
            .any(|s| !section(s).lines.is_empty() || section(s).total != 0)
    }

    /// A section's row and its lines; `kind` is the style of the lines.
    fn section(&mut self, section: fn(&StatementDto) -> &SectionDto, kind: RowKind, mark: &str) {
        let (head, line_kind) = match kind {
            RowKind::Informative => (RowKind::Informative, RowKind::Informative),
            _ => (RowKind::Section, RowKind::Line),
        };
        let label = format!("{}{mark}", section(self.current).label);
        self.row(head, label, &|s| Some(section(s).total));
        let mut keys: Vec<(LineKey, String)> = Vec::new();
        for statement in std::iter::once(self.current).chain(self.others.iter().copied()) {
            for line in &section(statement).lines {
                if !keys.iter().any(|(key, _)| *key == line.key) {
                    keys.push((line.key, line.label.clone()));
                }
            }
        }
        for (key, label) in keys {
            self.row(line_kind, label, &|s| {
                Some(
                    section(s)
                        .lines
                        .iter()
                        .find(|line| line.key == key)
                        .map_or(0, |line| line.amount),
                )
            });
        }
    }
}

/// The income statement table of the PDF, which the app's report screen shows too.
pub fn statement_table(report: &IncomeStatementReport, currency: Currency) -> MoneyTable {
    let lang = report.lang;
    let mut header = vec![
        text(lang, Label::ColumnItem).to_owned(),
        text(lang, Label::ColumnAmount).to_owned(),
        text(lang, Label::ColumnShare).to_owned(),
    ];
    let mut widths = vec![30, 18];
    let mut others = Vec::new();
    for comparison in [&report.previous, &report.last_year].into_iter().flatten() {
        header.push(comparison.period.label.clone());
        widths.push(30);
        others.push(&comparison.statement);
    }
    let mut table = StatementTable {
        current: &report.statement,
        others,
        currency,
        lang,
        rows: Vec::new(),
    };
    table.section(|s| &s.revenue, RowKind::Line, "");
    table.section(|s| &s.cost_of_sales, RowKind::Line, "");
    table.row(
        RowKind::Subtotal,
        text(lang, Label::GrossProfit).to_owned(),
        &|s| Some(s.gross_profit),
    );
    table.section(|s| &s.operating_expenses, RowKind::Line, "");
    table.row(
        RowKind::Subtotal,
        text(lang, Label::OperatingProfit).to_owned(),
        &|s| Some(s.operating_profit),
    );
    if table.has(|s| &s.other_income) {
        table.section(|s| &s.other_income, RowKind::Line, "");
    }
    if table.has(|s| &s.other_expenses) {
        table.section(|s| &s.other_expenses, RowKind::Line, "");
    }
    table.row(
        RowKind::Subtotal,
        text(lang, Label::ProfitBeforeTax).to_owned(),
        &|s| Some(s.profit_before_tax),
    );
    match &report.statement.isr_estimate {
        Some(estimate) => {
            let label = format!(
                "{} ({}){ESTIMATE_MARK}",
                estimate.label, estimate.regime_label
            );
            table.row(RowKind::Estimate, label, &|s| {
                s.isr_estimate.as_ref().map(|e| e.amount)
            });
            if table.has(|s| &s.income_tax_recorded) {
                table.section(
                    |s| &s.income_tax_recorded,
                    RowKind::Informative,
                    INFORMATIVE_MARK,
                );
            }
        }
        None => {
            if table.has(|s| &s.income_tax_recorded) {
                table.section(|s| &s.income_tax_recorded, RowKind::Line, "");
            }
        }
    }
    table.row(
        RowKind::Total,
        text(lang, Label::NetProfit).to_owned(),
        &|s| Some(s.net_profit),
    );
    MoneyTable {
        header,
        rows: table.rows,
        widths,
    }
}

/// The section headings of the income statement PDF.
#[derive(Debug, Serialize)]
struct IncomeHeadings {
    kpis: &'static str,
    flow: &'static str,
    statement: &'static str,
}

/// What `templates/income_statement.typ` reads from `data.json`.
#[derive(Debug, Serialize)]
struct IncomeStatementPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: IncomeHeadings,
    kpis: Vec<KpiCard>,
    /// Why there is no Sankey, when there is none.
    sankey_note: Option<&'static str>,
    table: MoneyTable,
    notes: Vec<String>,
}

/// Whether the statement table has an income tax recorded section: some period of the report
/// recorded ISR.
fn shows_recorded_tax(report: &IncomeStatementReport) -> bool {
    std::iter::once(&report.statement)
        .chain(report.previous.iter().map(|c| &c.statement))
        .chain(report.last_year.iter().map(|c| &c.statement))
        .any(|s| !s.income_tax_recorded.lines.is_empty() || s.income_tax_recorded.total != 0)
}

/// The mark a note of the income statement PDF starts with (`""` for none), or `None` for a
/// note the PDF does not list. The estimate's notes carry the marks of their rows, the
/// informative one only when its rows are shown (`shows_recorded_tax`); the Sankey's own note is
/// shown in place of the diagram, so it is not repeated among the notes.
fn note_mark(note: Note, shows_recorded_tax: bool) -> Option<&'static str> {
    match note {
        Note::IsrEstimate => Some(ESTIMATE_MARK),
        Note::IsrRecordedInformative if shows_recorded_tax => Some(INFORMATIVE_MARK),
        Note::IsrRecordedInformative | Note::IsrConfigInvalid | Note::UnpostedDepreciation => {
            Some("")
        }
        Note::SankeyUnavailable => None,
    }
}

/// The note texts of the income statement PDF, with their marks (see [`note_mark`]).
pub fn pdf_notes(report: &IncomeStatementReport, notes: &[Note]) -> Vec<String> {
    let shows = shows_recorded_tax(report);
    notes
        .iter()
        .filter_map(|note| {
            let mark = note_mark(*note, shows)?;
            let body = text(report.lang, note.label());
            Some(if mark.is_empty() {
                body.to_owned()
            } else {
                format!("{mark} {body}")
            })
        })
        .collect()
}

/// Everything the income-statement PDF of `request` is rendered from: its data, the Sankey and
/// the logo, the generation date and the file name. Public so that tests can read the text of
/// the document the endpoint renders. The same as [`pdf_document`] of
/// [`Template::IncomeStatement`].
pub async fn income_statement_pdf_document(
    state: &AppState,
    request: ReportQuery,
) -> Result<PdfDocument, ApiError> {
    pdf_document(state, Template::IncomeStatement, request).await
}

/// The figures a report PDF is built from, all read through one snapshot.
enum Built {
    Income(Box<IncomeBuilt>),
    Expenses(ExpensesReport),
    Sales(SalesReport),
    Inventory(InventoryReport),
    Vat(VatReport),
    OpenItems(OpenItemsReport, OpenItemKind),
    Money(MoneyAccountsReport),
    Assets(FixedAssetsReport),
    Package(Box<PackageBuilt>),
}

impl Built {
    /// The inventory report among the figures, if there is one.
    fn inventory_mut(&mut self) -> Option<&mut InventoryReport> {
        match self {
            Built::Inventory(report) => Some(report),
            Built::Package(package) => Some(&mut package.inventory),
            _ => None,
        }
    }
}

/// The figures of every report of the package.
struct PackageBuilt {
    income: IncomeBuilt,
    expenses: ExpensesReport,
    sales: SalesReport,
    inventory: InventoryReport,
    vat: VatReport,
    receivables: OpenItemsReport,
    payables: OpenItemsReport,
    money: MoneyAccountsReport,
    assets: FixedAssetsReport,
}

/// Whether `template` is read over a period (`period` required, `as_of` refused) or at a date.
/// The package is read over a period: its point-in-time reports are read at the period's end,
/// cut at today, as their own endpoints read them for the same period.
fn report_kind(template: Template) -> ReportKind {
    match template {
        Template::IncomeStatement
        | Template::Expenses
        | Template::Sales
        | Template::Vat
        | Template::Package => ReportKind::Flow,
        Template::Inventory
        | Template::Receivables
        | Template::Payables
        | Template::MoneyAccounts
        | Template::FixedAssets => ReportKind::PointInTime,
    }
}

/// The figures of `template`, every one read through `reader`: the same reports the JSON
/// endpoints answer with.
async fn build_report(
    reader: &mut dyn ReportReader,
    template: Template,
    prepared: &Prepared,
    products: &Products,
    accounts: &AccountNames,
) -> Result<Built, ApiError> {
    Ok(match template {
        Template::IncomeStatement => {
            Built::Income(Box::new(income_report(reader, prepared).await?))
        }
        Template::Expenses => Built::Expenses(expenses_report(reader, prepared).await?.0),
        Template::Sales => Built::Sales(sales_report(reader, prepared, products).await?),
        Template::Inventory => {
            Built::Inventory(inventory_report(reader, prepared, products).await?)
        }
        Template::Vat => Built::Vat(vat_report(reader, prepared).await?),
        Template::Receivables => Built::OpenItems(
            open_items_report(reader, prepared, OpenItemKind::Receivable).await?,
            OpenItemKind::Receivable,
        ),
        Template::Payables => Built::OpenItems(
            open_items_report(reader, prepared, OpenItemKind::Payable).await?,
            OpenItemKind::Payable,
        ),
        Template::MoneyAccounts => Built::Money(money_report(reader, prepared, accounts).await?),
        Template::FixedAssets => Built::Assets(assets_report(reader, prepared).await?),
        Template::Package => Built::Package(Box::new(PackageBuilt {
            income: income_report(reader, prepared).await?,
            expenses: expenses_report(reader, prepared).await?.0,
            sales: sales_report(reader, prepared, products).await?,
            inventory: inventory_report(reader, prepared, products).await?,
            vat: vat_report(reader, prepared).await?,
            receivables: open_items_report(reader, prepared, OpenItemKind::Receivable).await?,
            payables: open_items_report(reader, prepared, OpenItemKind::Payable).await?,
            money: money_report(reader, prepared, accounts).await?,
            assets: assets_report(reader, prepared).await?,
        })),
    })
}

/// The first part of a report PDF's file name, in `lang`.
fn pdf_stem(template: Template, lang: Lang) -> &'static str {
    let (es, en) = match template {
        Template::IncomeStatement => ("estado-de-resultados", "income-statement"),
        Template::Expenses => ("desglose-de-gastos", "expense-breakdown"),
        Template::Sales => ("ventas", "sales"),
        Template::Inventory => ("inventario", "inventory"),
        Template::Vat => ("iva", "vat"),
        Template::Receivables => ("cuentas-por-cobrar", "receivables"),
        Template::Payables => ("cuentas-por-pagar", "payables"),
        Template::MoneyAccounts => ("cuentas-de-dinero", "money-accounts"),
        Template::FixedAssets => ("activos-fijos", "fixed-assets"),
        Template::Package => ("paquete-de-reportes", "report-package"),
    };
    match lang {
        Lang::Es => es,
        Lang::En => en,
    }
}

/// Everything the PDF of `template` for `request` is rendered from: its data, the Sankey (the
/// income statement's, alone or in the package) and the logo, the generation date and the file
/// name. Public so that tests can read the text of the document the endpoints render.
///
/// The data is built from the same report the JSON endpoint answers with, every figure of it
/// (all eight reports, for the package) read through one snapshot. Settings, category, product
/// and account names, the profile and the logo are read before the snapshot opens, as for
/// every report.
pub async fn pdf_document(
    state: &AppState,
    template: Template,
    request: ReportQuery,
) -> Result<PdfDocument, ApiError> {
    let prepared = Prepared::new(state, request, report_kind(template)).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let profile = state.store.business_profile().await?;
    let logo = state.store.logo().await?;
    let products = match template {
        Template::Sales | Template::Inventory | Template::Package => products(state).await?,
        _ => Products::new(),
    };
    let accounts = match template {
        Template::MoneyAccounts | Template::Package => account_names(state).await?,
        _ => AccountNames::new(),
    };

    let mut reader = state.store.read_snapshot().await?;
    let built = build_report(reader.as_mut(), template, &prepared, &products, &accounts).await;
    drop(reader);
    let mut built = built?;
    if let Some(report) = built.inventory_mut() {
        describe_new_products(state, report, &products).await?;
    }

    let lang = prepared.resolved.lang;
    let today = state.clock.today();
    let page = PdfPage::new(&prepared, &profile, today);
    let (data, sankey_svg) = page.data(&built)?;
    Ok(PdfDocument {
        template,
        data,
        sankey_svg,
        logo,
        today,
        filename: pdf_filename(pdf_stem(template, lang), &prepared.resolved.spec, lang),
    })
}

/// Renders the PDF of `template` off the async runtime and offers it as a download.
async fn pdf_download(
    state: &AppState,
    template: Template,
    request: ReportQuery,
) -> Result<Response, ApiError> {
    let document = pdf_document(state, template, request).await?;
    let filename = document.filename.clone();
    let pdf = state.render.run(move || document.render()).await??;
    pdf_response(&filename, pdf)
}

/// The income statement as a PDF: the business header, the KPIs with their comparatives, the
/// Sankey, the statement and its notes, on A4 pages in the business's colours. Any signed-in
/// user can read it.
///
/// Takes the query of the income statement. The figures are those of
/// `GET /reports/income-statement`; the ISR estimate is marked as an estimate (`*`), and the
/// ISR recorded while an estimate is on as informative only (`†`). A period with no data gets
/// a PDF that says so in its Sankey. When the Sankey cannot be drawn (a negative section
/// total, or more categories in a column than the page holds) the PDF says why in its place.
/// A stored logo that cannot be drawn is left out.
///
/// The download is named `estado-de-resultados-<period>.pdf` / `income-statement-<period>.pdf`
/// (`2027-03`, `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on
/// every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/income-statement/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The income statement as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn income_statement_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::IncomeStatement, request).await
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
    async fn new(
        state: &AppState,
        request: ReportQuery,
        kind: ReportKind,
    ) -> Result<Prepared, ApiError> {
        let settings = state.store.settings().await?;
        let names: CategoryNames = state
            .store
            .list_categories()
            .await?
            .into_iter()
            .map(|category| (category.id, category.name))
            .collect();
        let resolved: ResolvedQuery = request.resolve(&settings, state.clock.today(), kind)?;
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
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
) -> Result<NoStoreJson<ExpensesReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::Flow).await?;

    let mut reader = state.store.read_snapshot().await?;
    let (report, _) = expenses_report(reader.as_mut(), &prepared).await?;
    drop(reader);

    Ok(no_store(report))
}

/// The expense breakdown of `prepared`, read through `reader`, and the remarks of its `notes`.
async fn expenses_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
) -> Result<(ExpensesReport, Vec<Note>), ApiError> {
    let settings = &prepared.settings;
    let current = build_income(reader, settings, prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(build_income(reader, settings, range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(build_income(reader, settings, range).await?);
    }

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
    let report = ExpensesReport {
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
    };
    Ok((report, notes))
}

/// A row of the sales report: a revenue category or a product.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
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
) -> Result<NoStoreJson<SalesReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::Flow).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let products = products(&state).await?;

    let mut reader = state.store.read_snapshot().await?;
    let report = sales_report(reader.as_mut(), &prepared, &products).await?;
    drop(reader);

    Ok(no_store(report))
}

/// What the reports show of a product.
struct ProductInfo {
    name: String,
    sku: Option<String>,
    kind: ProductKind,
    unit: String,
}

/// Every product by id: display data, read through the store before a snapshot opens.
type Products = HashMap<Uuid, ProductInfo>;

async fn products(state: &AppState) -> Result<Products, ApiError> {
    Ok(state
        .store
        .list_products()
        .await?
        .into_iter()
        .map(|product| {
            let info = ProductInfo {
                name: product.name,
                sku: product.sku,
                kind: product.kind,
                unit: product.unit,
            };
            (product.id, info)
        })
        .collect())
}

/// The sales report of `prepared`, read through `reader`.
async fn sales_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
    products: &Products,
) -> Result<SalesReport, ApiError> {
    let current = build_sales(reader, prepared.resolved.range).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(build_sales(reader, range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(build_sales(reader, range).await?);
    }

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
        |id| product_name(products, id, lang),
    )?;
    let total = current.total;
    Ok(SalesReport {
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
    })
}

/// The VAT of one calendar month of the period.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VatReport {
    pub period: PeriodDto,
    /// The date the pending VAT is read at (end of the day): the period's end, or today when
    /// the period ends later.
    pub as_of: NaiveDate,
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
    /// The VAT of sales not collected yet at the period's end, or today when the period ends
    /// later.
    pub output_pending: i64,
    /// The VAT of purchases and expenses not paid yet at the period's end, or today when the
    /// period ends later.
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
/// `output_pending` and `input_pending` are the VAT still pending at the period's end, or today
/// when the period ends later, as every point-in-time value. Comparatives are on `net`.
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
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
) -> Result<NoStoreJson<VatReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::Flow).await?;

    let mut reader = state.store.read_snapshot().await?;
    let report = vat_report(reader.as_mut(), &prepared).await?;
    drop(reader);

    Ok(no_store(report))
}

/// The VAT report of `prepared`, read through `reader`.
async fn vat_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
) -> Result<VatReport, ApiError> {
    let current = build_vat(reader, prepared.resolved.range, prepared.resolved.as_of).await?;
    let mut previous = None;
    if let Some((_, range)) = prepared.previous {
        previous = Some(vat_flow(reader, range).await?);
    }
    let mut last_year = None;
    if let Some((_, range)) = prepared.last_year {
        last_year = Some(vat_flow(reader, range).await?);
    }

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
    Ok(VatReport {
        period: prepared.current_period(),
        as_of: prepared.resolved.as_of,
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
    })
}

fn currency_code(currency: Currency) -> String {
    currency.code().to_owned()
}

/// What a point-in-time report answers with besides `200`.
macro_rules! point_in_time_errors {
    () => {
        "The period is incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, `as_of` falls outside the period, or a parameter is invalid or unknown (`validation_error`)"
    };
}

/// One product in stock.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InventoryRowDto {
    pub product_id: Uuid,
    #[schema(example = "Cable")]
    pub name: String,
    pub sku: Option<String>,
    /// One of `resale`, `raw_material` or `finished_good`.
    #[schema(value_type = String, example = "resale")]
    pub kind: ProductKind,
    /// As a decimal string with up to 3 decimals.
    #[schema(value_type = String, example = "60")]
    pub on_hand: Quantity,
    /// The unit of measure of `on_hand`, as the product has it.
    #[schema(example = "pza")]
    pub unit: String,
    /// The cost of what is on hand, in minor units of the base currency.
    pub value: i64,
    /// `value × 1000 / on_hand` with `on_hand` in thousandths of a unit, rounded half away from
    /// zero: the cost of one unit in minor units, for display only. `null` when nothing is on
    /// hand.
    pub unit_cost: Option<i64>,
}

/// The value of the stock of one kind of product.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InventoryKindTotalDto {
    /// One of `resale`, `raw_material` or `finished_good`.
    #[schema(value_type = String, example = "raw_material")]
    pub kind: ProductKind,
    /// The kind's name in the report's language: "Materias primas" / "Raw materials".
    #[schema(example = "Materias primas")]
    pub label: String,
    /// In minor units of the base currency.
    pub value: i64,
}

/// The shrinkage of one product over the period.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ShrinkageRowDto {
    pub product_id: Option<Uuid>,
    pub name: String,
    #[schema(value_type = String, example = "5")]
    pub quantity: Quantity,
    /// The unit of measure of `quantity`; `null` without a product.
    #[schema(example = "pza")]
    pub unit: Option<String>,
    /// The cost of the stock lost, in minor units of the base currency.
    pub amount: i64,
}

/// An inventory adjustment line whose kind was never recorded (an adjustment from before kinds
/// were recorded that mixed shrinkage and count lines). A cancelled line shows again with the
/// opposite sign on its cancellation's date.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UnclassifiedAdjustmentDto {
    pub date: NaiveDate,
    pub operation_id: Uuid,
    pub product_id: Option<Uuid>,
    pub name: String,
    #[schema(value_type = String, example = "2")]
    pub quantity: Quantity,
    /// The unit of measure of `quantity`; `null` without a product.
    #[schema(example = "pza")]
    pub unit: Option<String>,
    /// The cost of the stock the line took out.
    pub cost_out: i64,
    /// The value of the stock the line brought in.
    pub value_in: i64,
}

/// The shrinkage of the period: what inventory adjustments of kind `shrinkage` took out, net of
/// cancellations. `total` equals the shrinkage line of the income statement of the same period.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ShrinkageDto {
    /// "Mermas" / "Shrinkage".
    pub label: String,
    pub total: i64,
    /// By descending amount, then name.
    pub rows: Vec<ShrinkageRowDto>,
    /// "Ajustes sin clasificar" / "Unclassified adjustments".
    pub unclassified_label: String,
    /// Not counted in `total`, by date.
    pub unclassified: Vec<UnclassifiedAdjustmentDto>,
}

/// The inventory at a date and the shrinkage of a period (spec §8.2).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InventoryReport {
    /// The date the stock is read at (end of the day).
    pub as_of: NaiveDate,
    /// The period of the shrinkage.
    pub period: PeriodDto,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// Products with something on hand or some value, by name.
    pub rows: Vec<InventoryRowDto>,
    /// The value of `rows` by product kind, only the kinds that have some: resale goods, raw
    /// materials, finished goods.
    pub by_kind: Vec<InventoryKindTotalDto>,
    /// The sum of `by_kind`.
    pub total_value: i64,
    /// The total value at the end of the previous period (`compare=previous` or `both`).
    pub previous_total_value: Option<i64>,
    pub previous_period: Option<PeriodDto>,
    pub shrinkage: ShrinkageDto,
}

fn product_name(products: &Products, id: Option<Uuid>, lang: Lang) -> String {
    id.and_then(|id| products.get(&id).map(|product| product.name.clone()))
        .unwrap_or_else(|| text(lang, Label::NoProduct).to_owned())
}

fn product_unit(products: &Products, id: Option<Uuid>) -> Option<String> {
    id.and_then(|id| products.get(&id).map(|product| product.unit.clone()))
}

/// The stock at a date with its value, and the shrinkage of a period. Any signed-in user can
/// read it.
///
/// `period` is optional: `as_of` defaults to the period's end (today when it ends later), or to
/// today without a period, whose shrinkage is then that of the month of `as_of`. Stock counts
/// an operation while it is in force: dated on or before `as_of` and not cancelled by then, so
/// `total_value` equals the Inventory balance of the ledger on that date. The shrinkage reads
/// the inventory adjustment lines of kind `shrinkage` in the period (a cancellation takes them
/// back on its own date) and equals the income statement's shrinkage line; lines whose kind was
/// never recorded are listed apart under `unclassified`.
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/inventory",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The inventory at the date", body = InventoryReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn inventory(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<NoStoreJson<InventoryReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::PointInTime).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let products = products(&state).await?;

    let mut reader = state.store.read_snapshot().await?;
    let mut report = inventory_report(reader.as_mut(), &prepared, &products).await?;
    drop(reader);
    describe_new_products(&state, &mut report, &products).await?;

    Ok(no_store(report))
}

/// The inventory report of `prepared`, read through `reader`.
async fn inventory_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
    products: &Products,
) -> Result<InventoryReport, ApiError> {
    let resolved = prepared.resolved;
    let figures = build_inventory(
        reader,
        resolved.as_of,
        resolved.range,
        prepared.previous.map(|(_, range)| range.to),
    )
    .await?;

    let lang = resolved.lang;
    let mut rows = Vec::with_capacity(figures.stock.len());
    for row in &figures.stock {
        rows.push(InventoryRowDto {
            product_id: row.product_id,
            name: String::new(),
            sku: None,
            kind: ProductKind::Resale,
            on_hand: row.on_hand,
            unit: String::new(),
            value: row.value_base,
            unit_cost: unit_cost(row.value_base, row.on_hand)?,
        });
    }
    let shrinkage = &figures.shrinkage;
    let shrinkage_rows = shrinkage
        .by_product
        .iter()
        .map(|(id, figures)| ShrinkageRowDto {
            product_id: *id,
            name: String::new(),
            quantity: figures.quantity,
            unit: None,
            amount: figures.amount,
        })
        .collect();
    let unclassified = shrinkage
        .unclassified
        .iter()
        .map(|line| UnclassifiedAdjustmentDto {
            date: line.date,
            operation_id: line.operation_id,
            product_id: line.product_id,
            name: String::new(),
            quantity: line.quantity,
            unit: None,
            cost_out: line.cost_out,
            value_in: line.value_in,
        })
        .collect();
    let mut report = InventoryReport {
        as_of: resolved.as_of,
        period: prepared.current_period(),
        currency: prepared.currency(),
        lang,
        rows,
        by_kind: Vec::new(),
        total_value: figures.total_value,
        previous_total_value: figures.previous_total_value,
        previous_period: prepared.previous_period(),
        shrinkage: ShrinkageDto {
            label: text(lang, Label::Shrinkage).to_owned(),
            total: shrinkage.total,
            rows: shrinkage_rows,
            unclassified_label: text(lang, Label::UnclassifiedAdjustments).to_owned(),
            unclassified,
        },
    };
    report.describe(products)?;
    Ok(report)
}

impl InventoryReport {
    /// Fills in what `products` say of each row (name, SKU, kind and unit) and what follows from
    /// it: the order of the rows and the value by kind. The figures do not change.
    fn describe(&mut self, products: &Products) -> Result<(), ApiError> {
        let lang = self.lang;
        for row in &mut self.rows {
            let id = Some(row.product_id);
            let product = products.get(&row.product_id);
            row.name = product_name(products, id, lang);
            row.sku = product.and_then(|product| product.sku.clone());
            // Only a product added after `products` was read is missing from it; then
            // `describe_new_products` describes the report again.
            row.kind = product.map_or(ProductKind::Resale, |product| product.kind);
            row.unit = product_unit(products, id).unwrap_or_default();
        }
        self.rows.sort_by(|a, b| {
            (a.name.as_bytes(), a.product_id).cmp(&(b.name.as_bytes(), b.product_id))
        });
        let values: Vec<(ProductKind, i64)> =
            self.rows.iter().map(|row| (row.kind, row.value)).collect();
        self.by_kind = value_by_kind(&values)?
            .into_iter()
            .map(|(kind, value)| InventoryKindTotalDto {
                kind,
                label: text(lang, views::product_kind_label(kind)).to_owned(),
                value,
            })
            .collect();
        for row in &mut self.shrinkage.rows {
            row.name = product_name(products, row.product_id, lang);
            row.unit = product_unit(products, row.product_id);
        }
        self.shrinkage.rows.sort_by(|a, b| {
            b.amount
                .cmp(&a.amount)
                .then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
                .then_with(|| a.product_id.cmp(&b.product_id))
        });
        for line in &mut self.shrinkage.unclassified {
            line.name = product_name(products, line.product_id, lang);
            line.unit = product_unit(products, line.product_id);
        }
        Ok(())
    }
}

/// Describes `report` again when it has a row of a product that `products` lack: one added
/// between reading them and opening the snapshot. It reads the products through the store, so
/// the snapshot must be closed by now (see `Prepared::new`).
async fn describe_new_products(
    state: &AppState,
    report: &mut InventoryReport,
    known: &Products,
) -> Result<(), ApiError> {
    let shrinkage = &report.shrinkage;
    let mut shown = (report.rows.iter().map(|row| row.product_id))
        .chain(shrinkage.rows.iter().filter_map(|row| row.product_id))
        .chain(
            shrinkage
                .unclassified
                .iter()
                .filter_map(|line| line.product_id),
        );
    if shown.all(|id| known.contains_key(&id)) {
        return Ok(());
    }
    report.describe(&products(state).await?)
}

/// One open item with its ageing.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenItemRowDto {
    pub open_item_id: Uuid,
    /// The sale, purchase, expense, asset purchase or opening that created it.
    pub operation_id: Uuid,
    pub document_date: NaiveDate,
    pub contact_id: Option<Uuid>,
    /// The contact's name; `null` without a contact.
    pub contact: Option<String>,
    /// The item's currency.
    #[schema(example = "MXN")]
    pub currency: String,
    /// What was still owed on `as_of`, in minor units of `currency`.
    pub outstanding: i64,
    /// The same in the base currency, at the value it is carried at.
    pub outstanding_base: i64,
    pub due_date: Option<NaiveDate>,
    /// `as_of − due_date` in days, 0 when it is not due yet, `null` without a due date.
    pub days_overdue: Option<i64>,
    /// `not_due`, `d1_30`, `d31_60`, `d61_90`, `over_90` or `no_due_date`.
    #[schema(example = "d1_30")]
    pub bucket: String,
}

/// The total of one ageing bucket.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BucketDto {
    #[schema(example = "d31_60")]
    pub key: String,
    #[schema(example = "Vencido de 31 a 60 días")]
    pub label: String,
    /// In minor units of the base currency.
    pub amount: i64,
    /// How many items fall in it.
    pub items: i64,
}

/// A contact's amount in one bucket.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BucketAmountDto {
    #[schema(example = "d31_60")]
    pub key: String,
    pub amount: i64,
}

/// The ageing of one contact.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ContactAgeingDto {
    /// `null` for the items without a contact.
    pub contact_id: Option<Uuid>,
    /// The contact's name, or "Sin contacto" / "No contact".
    pub contact: String,
    /// Every bucket, in the order of the report's `buckets`.
    pub buckets: Vec<BucketAmountDto>,
    pub total: i64,
}

/// Receivables or payables at a date with their ageing (spec §8.2). Amounts are in minor units
/// of the base currency unless a field says otherwise.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenItemsReport {
    pub as_of: NaiveDate,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// By due date, those without one last.
    pub rows: Vec<OpenItemRowDto>,
    /// `not_due`, `d1_30`, `d31_60`, `d61_90`, `over_90` and `no_due_date`, in that order.
    pub buckets: Vec<BucketDto>,
    /// By name (compared byte by byte), the items without a contact last.
    pub contacts: Vec<ContactAgeingDto>,
    /// The sum of `outstanding_base`: the ledger's receivables balance on `as_of`, or minus its
    /// payables balance.
    pub total: i64,
}

fn bucket_label(bucket: Bucket) -> Label {
    match bucket {
        Bucket::NotDue => Label::BucketNotDue,
        Bucket::D1To30 => Label::BucketD1To30,
        Bucket::D31To60 => Label::BucketD31To60,
        Bucket::D61To90 => Label::BucketD61To90,
        Bucket::Over90 => Label::BucketOver90,
        Bucket::NoDueDate => Label::BucketNoDueDate,
    }
}

async fn open_items_response(
    state: AppState,
    request: ReportQuery,
    kind: OpenItemKind,
) -> Result<NoStoreJson<OpenItemsReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::PointInTime).await?;

    let mut reader = state.store.read_snapshot().await?;
    let report = open_items_report(reader.as_mut(), &prepared, kind).await?;
    drop(reader);

    Ok(no_store(report))
}

/// The receivables or payables report of `prepared`, read through `reader`.
async fn open_items_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
    kind: OpenItemKind,
) -> Result<OpenItemsReport, ApiError> {
    let as_of = prepared.resolved.as_of;
    let figures = build_open_items(reader, kind, as_of).await?;

    let lang = prepared.resolved.lang;
    let rows = figures
        .items
        .iter()
        .map(|aged| OpenItemRowDto {
            open_item_id: aged.item.item.id,
            operation_id: aged.item.item.operation_id,
            document_date: aged.item.document_date,
            contact_id: aged.item.item.contact_id,
            contact: aged.item.contact_name.clone(),
            currency: currency_code(aged.item.item.currency),
            outstanding: aged.item.item.outstanding,
            outstanding_base: aged.item.item.outstanding_base,
            due_date: aged.item.item.due_date,
            days_overdue: aged.days_overdue,
            bucket: aged.bucket.key().to_owned(),
        })
        .collect();
    let buckets = Bucket::ALL
        .iter()
        .map(|bucket| BucketDto {
            key: bucket.key().to_owned(),
            label: text(lang, bucket_label(*bucket)).to_owned(),
            amount: figures.totals.amount(*bucket),
            items: figures.totals.count(*bucket),
        })
        .collect();
    let contacts = figures
        .contacts
        .iter()
        .map(|contact| ContactAgeingDto {
            contact_id: contact.contact_id,
            contact: contact
                .name
                .clone()
                .unwrap_or_else(|| text(lang, Label::NoContact).to_owned()),
            buckets: Bucket::ALL
                .iter()
                .map(|bucket| BucketAmountDto {
                    key: bucket.key().to_owned(),
                    amount: contact.totals.amount(*bucket),
                })
                .collect(),
            total: contact.totals.total,
        })
        .collect();
    Ok(OpenItemsReport {
        as_of,
        currency: prepared.currency(),
        lang,
        rows,
        buckets,
        contacts,
        total: figures.totals.total,
    })
}

/// What customers owed at a date, aged by due date. Any signed-in user can read it.
///
/// `period` is optional: `as_of` defaults to the period's end (today when it ends later), or to
/// today. An item counts while its operation is in force on `as_of`, less the collections in
/// force then, so `total` equals the ledger's receivables balance on that date. Ageing is by
/// `as_of − due_date` in days: 0 or less is `not_due`, then `d1_30`, `d31_60`, `d61_90` and
/// `over_90`; an item without a due date is `no_due_date`. Totals are per bucket and per
/// contact, in the base currency.
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/receivables",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Receivables with their ageing", body = OpenItemsReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn receivables(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<NoStoreJson<OpenItemsReport>, ApiError> {
    open_items_response(state, request, OpenItemKind::Receivable).await
}

/// What the business owed at a date, aged by due date. Any signed-in user can read it.
///
/// As the receivables report, over payables: `total` equals minus the ledger's payables balance
/// on `as_of`.
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/payables",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Payables with their ageing", body = OpenItemsReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn payables(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<NoStoreJson<OpenItemsReport>, ApiError> {
    open_items_response(state, request, OpenItemKind::Payable).await
}

/// One money movement.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MoneyMovementDto {
    /// The operation's date.
    pub date: NaiveDate,
    pub operation_id: Uuid,
    /// The operation's kind, such as `sale`, `transfer` or `cancellation`.
    #[schema(example = "sale")]
    pub kind: String,
    /// The operation's memo.
    pub memo: String,
    /// In minor units of the account's currency: positive in, negative out.
    pub amount: i64,
    /// The same in the base currency.
    pub amount_base: i64,
}

/// One money account over the period. Amounts are in minor units of the account's currency
/// except `closing_base`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MoneyAccountDto {
    pub id: Uuid,
    pub name: String,
    #[schema(example = "MXN")]
    pub currency: String,
    /// The balance at the end of the day before the period.
    pub opening: i64,
    pub inflows: i64,
    pub outflows: i64,
    /// `opening + inflows − outflows`: the balance at the report's `as_of`.
    pub closing: i64,
    /// The closing balance in the base currency.
    pub closing_base: i64,
    /// By date, oldest first.
    pub movements: Vec<MoneyMovementDto>,
    /// The report's movement list was cut (see the report's `movements_truncated`), so this
    /// account may have more movements than listed. The balances and flows are always whole.
    pub movements_truncated: bool,
}

/// Money account balances and movements over a period (spec §8.2).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MoneyAccountsReport {
    pub period: PeriodDto,
    /// The date the balances are read at (end of the day): the period's end, or today when the
    /// period ends later. Flows and movements cover the period up to it.
    pub as_of: NaiveDate,
    /// The base currency of `closing_base`.
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// Every money account, inactive ones included, oldest first.
    pub accounts: Vec<MoneyAccountDto>,
    /// More than 1000 movements fell in the period: the lists stop at the first 1000 (by date,
    /// over every account).
    pub movements_truncated: bool,
}

/// Each money account's opening balance, inflows, outflows and closing balance over a period,
/// with its movements. Any signed-in user can read it.
///
/// `period` is optional; without one the period is the month of `as_of` (today by default).
/// `as_of` defaults to the period's end, or today when the period ends later; an explicit one
/// must fall within the period. The opening balance is the one at the end of the day before the
/// period, the closing balance the one at `as_of`, and the flows and movements those from the
/// period's start to `as_of`, so a movement dated after `as_of` counts nowhere. A period that
/// starts after today shows each account's balance today, with no flows. A cancellation counts
/// on its own date with the opposite sign: a cancelled receipt is an outflow then.
/// `opening + inflows − outflows = closing` always holds, even when the movement lists are cut
/// at 1000 movements (`movements_truncated`).
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/money-accounts",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Money accounts over the period", body = MoneyAccountsReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn money_accounts(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<NoStoreJson<MoneyAccountsReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::PointInTime).await?;
    // Display data, read before the snapshot opens (see `Prepared::new`).
    let accounts = account_names(&state).await?;

    let mut reader = state.store.read_snapshot().await?;
    let report = money_report(reader.as_mut(), &prepared, &accounts).await?;
    drop(reader);

    Ok(no_store(report))
}

/// Every money account's name and currency, by id: display data, read through the store before
/// a snapshot opens.
type AccountNames = HashMap<Uuid, (String, Currency)>;

async fn account_names(state: &AppState) -> Result<AccountNames, ApiError> {
    Ok(state
        .store
        .list_money_accounts()
        .await?
        .into_iter()
        .map(|account| (account.id, (account.name, account.currency)))
        .collect())
}

/// The money accounts report of `prepared`, read through `reader`.
async fn money_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
    accounts: &AccountNames,
) -> Result<MoneyAccountsReport, ApiError> {
    let as_of = prepared.resolved.as_of;
    let figures = build_money(reader, prepared.resolved.range, as_of, MOVEMENT_LIMIT).await?;

    let truncated = figures.truncated;
    let rows = figures
        .accounts
        .into_iter()
        // An account created after the names were read has no name to show; it had no
        // movements then and is left out.
        .filter_map(|account| {
            let (name, currency) = accounts.get(&account.id)?.clone();
            Some(MoneyAccountDto {
                id: account.id,
                name,
                currency: currency_code(currency),
                opening: account.opening,
                inflows: account.inflows,
                outflows: account.outflows,
                closing: account.closing,
                closing_base: account.closing_base,
                movements: account
                    .movements
                    .into_iter()
                    .map(|movement| MoneyMovementDto {
                        date: movement.date,
                        operation_id: movement.operation_id,
                        kind: movement.kind.key().to_owned(),
                        memo: movement.memo,
                        amount: movement.amount,
                        amount_base: movement.amount_base,
                    })
                    .collect(),
                movements_truncated: truncated,
            })
        })
        .collect();
    Ok(MoneyAccountsReport {
        period: prepared.current_period(),
        as_of,
        currency: prepared.currency(),
        lang: prepared.resolved.lang,
        accounts: rows,
        movements_truncated: truncated,
    })
}

/// One fixed asset at the report's date. Amounts are in minor units of the base currency.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FixedAssetRowDto {
    pub id: Uuid,
    pub name: String,
    /// `computer`, `furniture`, `machinery`, `vehicle` or `other`.
    #[schema(example = "furniture")]
    pub category: String,
    /// The date of the purchase or opening that brought it in.
    pub acquired_on: NaiveDate,
    pub cost: i64,
    /// The depreciation up to `as_of`, months the period close has not posted yet included.
    pub accumulated: i64,
    /// `cost − accumulated`.
    pub book_value: i64,
    /// The depreciation of the period: posted plus not yet posted, as on the income statement.
    pub depreciation_in_period: i64,
    /// `active`, `disposed` or `fully_depreciated`.
    #[schema(example = "active")]
    pub status: String,
    pub status_label: String,
}

/// Fixed assets at a date (spec §8.2).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FixedAssetsReport {
    pub as_of: NaiveDate,
    /// The period of `depreciation_in_period`.
    pub period: PeriodDto,
    #[schema(example = "MXN")]
    pub currency: String,
    #[schema(value_type = String, example = "es")]
    pub lang: Lang,
    /// By name.
    pub rows: Vec<FixedAssetRowDto>,
}

fn state_label(state: AssetState) -> Label {
    match state {
        AssetState::Active => Label::AssetActive,
        AssetState::Disposed => Label::AssetDisposed,
        AssetState::FullyDepreciated => Label::AssetFullyDepreciated,
    }
}

/// The fixed assets held at a date with their cost, depreciation and book value. Any signed-in
/// user can read it.
///
/// `period` is optional: `as_of` defaults to the period's end (today when it ends later), or to
/// today, with the month of `as_of` as the period. An asset is listed while its purchase (or
/// the opening that loaded it) is in force on `as_of`, disposed ones included. `accumulated`
/// adds to the depreciation posted by `as_of` the months not posted yet whose month end is on
/// or before `as_of`, unless the asset is disposed by then. `depreciation_in_period` is the
/// depreciation posted in the period plus that of its months not posted yet (the same months
/// the income statement adds), so the rows add up to the income statement's depreciation.
///
/// The answer is computed on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/fixed-assets",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Fixed assets at the date", body = FixedAssetsReport),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn fixed_assets(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<NoStoreJson<FixedAssetsReport>, ApiError> {
    let prepared = Prepared::new(&state, request, ReportKind::PointInTime).await?;

    let mut reader = state.store.read_snapshot().await?;
    let report = assets_report(reader.as_mut(), &prepared).await?;
    drop(reader);

    Ok(no_store(report))
}

/// The fixed assets report of `prepared`, read through `reader`.
async fn assets_report(
    reader: &mut dyn ReportReader,
    prepared: &Prepared,
) -> Result<FixedAssetsReport, ApiError> {
    let resolved = prepared.resolved;
    let figures = build_assets(reader, resolved.as_of, resolved.range).await?;

    let lang = resolved.lang;
    let rows = figures
        .into_iter()
        .map(|figures| FixedAssetRowDto {
            id: figures.at.asset.id,
            name: figures.at.asset.name,
            category: figures.at.asset.category.key().to_owned(),
            acquired_on: figures.at.acquired_on,
            cost: figures.at.asset.cost_base,
            accumulated: figures.accumulated,
            book_value: figures.book_value,
            depreciation_in_period: figures.depreciation_in_period,
            status: figures.state.key().to_owned(),
            status_label: text(lang, state_label(figures.state)).to_owned(),
        })
        .collect();
    Ok(FixedAssetsReport {
        as_of: resolved.as_of,
        period: prepared.current_period(),
        currency: prepared.currency(),
        lang,
        rows,
    })
}

/// The expense breakdown as a PDF, on A4 pages in the business's colours. Any signed-in user can
/// read it.
///
/// Takes the query of `GET /reports/expenses`, whose figures it prints: the total expenses with
/// their comparatives, then each level and its lines with their share of the total and the amounts
/// of the comparison periods, and the notes. A stored logo that cannot be drawn is left out.
///
/// The download is named `desglose-de-gastos-<period>.pdf` / `expense-breakdown-<period>.pdf`
/// (`2027-03`, `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every
/// request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/expenses/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The expense breakdown as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn expenses_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Expenses, request).await
}

/// Sales by revenue category and by product as a PDF, on A4 pages in the business's colours. Any
/// signed-in user can read it.
///
/// Takes the query of `GET /reports/sales`, whose figures it prints: revenue, cost and gross profit
/// with the change of revenue against the comparison periods, then a table by category and one by
/// product. A stored logo that cannot be drawn is left out.
///
/// The download is named `ventas-<period>.pdf` / `sales-<period>.pdf` (`2027-03`, `2027-t1` /
/// `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and never
/// cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/sales/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Sales by category and product as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn sales_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Sales, request).await
}

/// The inventory as a PDF, on A4 pages in the business's colours. Any signed-in user can read it.
///
/// Takes the query of `GET /reports/inventory`, whose figures it prints: the stock and its value at
/// `as_of`, then the shrinkage of the period and the adjustments whose kind was never recorded,
/// when there are any. A stored logo that cannot be drawn is left out.
///
/// The download is named `inventario-<period>.pdf` / `inventory-<period>.pdf` (`2027-03`, `2027-t1`
/// / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and never
/// cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/inventory/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "The inventory as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn inventory_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Inventory, request).await
}

/// VAT on a cash basis as a PDF, on A4 pages in the business's colours. Any signed-in user can read
/// it.
///
/// Takes the query of `GET /reports/vat`, whose figures it prints: VAT collected, VAT paid and the
/// balance with its comparatives, month by month, then what is still pending at the end of the
/// period. A stored logo that cannot be drawn is left out.
///
/// The download is named `iva-<period>.pdf` / `vat-<period>.pdf` (`2027-03`, `2027-t1` / `2027-q1`,
/// `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and never cached
/// (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/vat/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "VAT on a cash basis as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn vat_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Vat, request).await
}

/// The receivables as a PDF, on A4 pages in the business's colours. Any signed-in user can read it.
///
/// Takes the query of `GET /reports/receivables`, whose figures it prints: the total at `as_of`,
/// the ageing by bucket and by contact, then every open item. A stored logo that cannot be drawn is
/// left out.
///
/// The download is named `cuentas-por-cobrar-<period>.pdf` / `receivables-<period>.pdf` (`2027-03`,
/// `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and
/// never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/receivables/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Receivables as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn receivables_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Receivables, request).await
}

/// The payables as a PDF, on A4 pages in the business's colours. Any signed-in user can read it.
///
/// Takes the query of `GET /reports/payables`, whose figures it prints: the total at `as_of`, the
/// ageing by bucket and by contact, then every open item. A stored logo that cannot be drawn is
/// left out.
///
/// The download is named `cuentas-por-pagar-<period>.pdf` / `payables-<period>.pdf` (`2027-03`,
/// `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and
/// never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/payables/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Payables as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn payables_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Payables, request).await
}

/// The money accounts as a PDF, on A4 pages in the business's colours. Any signed-in user can read
/// it.
///
/// Takes the query of `GET /reports/money-accounts`, whose figures it prints: each account's
/// opening balance, inflows, outflows and closing balance, then the movements of each account that
/// had any (at most 1000 in all, as in the JSON). A stored logo that cannot be drawn is left out.
///
/// The download is named `cuentas-de-dinero-<period>.pdf` / `money-accounts-<period>.pdf`
/// (`2027-03`, `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every
/// request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/money-accounts/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Money accounts as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn money_accounts_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::MoneyAccounts, request).await
}

/// The fixed assets as a PDF, on A4 pages in the business's colours. Any signed-in user can read
/// it.
///
/// Takes the query of `GET /reports/fixed-assets`, whose figures it prints: the totals, then each
/// asset's cost, accumulated depreciation, book value and depreciation of the period, with its
/// state. A stored logo that cannot be drawn is left out.
///
/// The download is named `activos-fijos-<period>.pdf` / `fixed-assets-<period>.pdf` (`2027-03`,
/// `2027-t1` / `2027-q1`, `2027`, or `2027-01-01_2027-06-30`). It is generated on every request and
/// never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/fixed-assets/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Fixed assets as a PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = point_in_time_errors!(), body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn fixed_assets_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::FixedAssets, request).await
}

/// Every report of spec §8.2 in one PDF: a cover with the logo, the business and the period, then
/// the income statement, the expense breakdown, sales, the inventory, VAT, receivables, payables,
/// money accounts and fixed assets, in that order, each from a new page with its own header. Any
/// signed-in user can read it.
///
/// Takes the query of the income statement: `period` is required and `as_of` is refused. The
/// point-in-time reports (inventory, receivables, payables, money accounts, fixed assets) are
/// read at the period's end, or today when the period ends later, as their own endpoints read
/// them for the same period. Every section prints the figures its own endpoint answers with,
/// all read through one snapshot. A stored logo that cannot be drawn is left out.
///
/// The download is named `paquete-de-reportes-<period>.pdf` / `report-package-<period>.pdf`. It is
/// generated on every request and never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/reports/package/pdf",
    tag = "reports",
    security(("bearer" = [])),
    params(ReportQuery),
    responses(
        (status = 200, description = "Every report as one PDF document", content(("application/pdf"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The period is missing, incomplete, has fields its kind does not take, is not a valid date range, is longer than five years, or a parameter is invalid or unknown, `as_of` included (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the PDF could not be rendered", body = ErrorBody),
        (status = 503, description = "Too many PNG or PDF reports are being rendered at once; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn package_pdf(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(request): ApiQuery<ReportQuery>,
) -> Result<Response, ApiError> {
    pdf_download(&state, Template::Package, request).await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gridflow_store_sqlite::SqliteStore;
    use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};

    use super::*;
    use crate::clock::FixedClock;
    use crate::reports::limit::{BackupLimiter, RenderLimiter};
    use crate::{LoginLimiter, SetupGate, TrustedProxies};

    #[tokio::test]
    async fn a_product_added_before_the_snapshot_is_described_from_a_second_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .foreign_keys(false);
        let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
        for sql in [
            include_str!("../../../store-sqlite/tests/fixtures/schema_11.sql"),
            "UPDATE products SET kind = 'finished_good' WHERE name = 'Cable'",
        ] {
            sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
        }
        conn.close().await.unwrap();
        let state = AppState {
            store: Arc::new(SqliteStore::open_file(&path).await.unwrap()),
            fx: None,
            clock: Arc::new(FixedClock(NaiveDate::from_ymd_opt(2027, 4, 15).unwrap())),
            render: RenderLimiter::default(),
            backup: BackupLimiter::default(),
            login: LoginLimiter::default(),
            trusted_proxies: TrustedProxies::default(),
            setup: SetupGate::Open,
        };
        let request: ReportQuery = serde_urlencoded::from_str("period=year&year=2027").unwrap();
        let prepared = Prepared::new(&state, request, ReportKind::PointInTime)
            .await
            .unwrap();
        let all = products(&state).await.unwrap();
        let mut before = products(&state).await.unwrap();
        before.retain(|_, product| product.name != "Cable");

        let mut reader = state.store.read_snapshot().await.unwrap();
        let expected = inventory_report(reader.as_mut(), &prepared, &all)
            .await
            .unwrap();
        let mut report = inventory_report(reader.as_mut(), &prepared, &before)
            .await
            .unwrap();
        drop(reader);
        describe_new_products(&state, &mut report, &before)
            .await
            .unwrap();

        let row = report.rows.iter().find(|row| row.name == "Cable").unwrap();
        assert_eq!(
            (row.kind, row.unit.as_str()),
            (ProductKind::FinishedGood, "m")
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
    }

    fn printed(change_bp: Option<i64>, trend: TrendDto) -> (&'static str, &'static str, String) {
        let change = ChangeDto {
            amount: 100,
            change_bp,
            trend,
        };
        let printed = kpi_change(&change, "vs. x".to_owned(), Better::Higher);
        (printed.arrow, printed.tone, printed.change)
    }

    #[test]
    fn kpi_changes_that_print_as_zero_have_no_arrow() {
        for (bp, trend) in [
            (1, TrendDto::Up),
            (4, TrendDto::Up),
            (-1, TrendDto::Down),
            (-4, TrendDto::Down),
        ] {
            assert_eq!(
                printed(Some(bp), trend),
                ("–", "flat", "0.0%".to_owned()),
                "{bp}"
            );
        }
        assert_eq!(
            printed(Some(5), TrendDto::Up),
            ("▲", "good", "+0.1%".to_owned())
        );
        assert_eq!(
            printed(Some(-5), TrendDto::Down),
            ("▼", "bad", "-0.1%".to_owned())
        );
    }

    #[test]
    fn kpi_change_colours_follow_which_way_is_better() {
        let rise = ChangeDto {
            amount: 100,
            change_bp: Some(1250),
            trend: TrendDto::Up,
        };
        let tone = |better| kpi_change(&rise, String::new(), better).tone;
        assert_eq!(tone(Better::Higher), "good");
        assert_eq!(tone(Better::Lower), "bad");
        assert_eq!(tone(Better::Neither), "flat");
        assert_eq!(kpi_change(&rise, String::new(), Better::Neither).arrow, "▲");
    }

    #[test]
    fn income_statement_notes_and_their_marks() {
        assert_eq!(note_mark(Note::IsrEstimate, false), Some(ESTIMATE_MARK));
        assert_eq!(
            note_mark(Note::IsrRecordedInformative, true),
            Some(INFORMATIVE_MARK)
        );
        assert_eq!(note_mark(Note::IsrRecordedInformative, false), Some(""));
        assert_eq!(note_mark(Note::IsrConfigInvalid, true), Some(""));
        assert_eq!(note_mark(Note::UnpostedDepreciation, true), Some(""));
        assert_eq!(note_mark(Note::SankeyUnavailable, true), None);
    }

    #[test]
    fn kpi_changes_without_a_comparable_change_show_no_trend() {
        assert_eq!(printed(None, TrendDto::Up), ("", "flat", "—".to_owned()));
        assert_eq!(printed(None, TrendDto::Down), ("", "flat", "—".to_owned()));
        assert_eq!(
            printed(Some(0), TrendDto::Up),
            ("–", "flat", "0.0%".to_owned())
        );
        assert_eq!(
            printed(Some(0), TrendDto::Down),
            ("–", "flat", "0.0%".to_owned())
        );
        assert_eq!(
            printed(Some(0), TrendDto::Flat),
            ("–", "flat", "0.0%".to_owned())
        );
        assert_eq!(
            printed(Some(1250), TrendDto::Up),
            ("▲", "good", "+12.5%".to_owned())
        );
        assert_eq!(
            printed(Some(-500), TrendDto::Down),
            ("▼", "bad", "-5.0%".to_owned())
        );
    }
}
