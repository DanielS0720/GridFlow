//! The report screen (spec §8.3): the nine reports of a period as tables, with their key
//! figures, comparatives and notes, the income statement's Sankey with hover text, and the PDF
//! and PNG downloads saved where the user chooses.
//!
//! The period is checked by the API's own rules (`ReportQuery::resolve`) before any request, so
//! its errors show under the fields. Amounts, percentages and changes are printed by the
//! reports' own formatting, the same as the PDFs.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use gridflow_api::error::ApiError;
use gridflow_api::reports::Note;
use gridflow_api::reports::build::assets::AssetState;
use gridflow_api::reports::format;
use gridflow_api::reports::i18n::{Label, Lang, text};
use gridflow_api::reports::pdf::{
    Align, DataTable, KpiCard, MoneyTable, RowKind, TableColumn, TableRow,
};
use gridflow_api::reports::query::{Compare, PeriodKind, ReportKind, ReportQuery};
use gridflow_api::routes::reports::{
    Better, ChangeDto, ExpensesReport, FixedAssetsReport, IncomeStatementReport, InventoryReport,
    MoneyAccountsReport, OpenItemsReport, PeriodDto, SalesReport, SalesRowDto, SalesTotalsDto,
    VatReport, asset_category_label, change, change_cell, kpi_cards, kpi_changes,
    operation_kind_label, pdf_notes, statement_table,
};
use gridflow_api::routes::settings::SettingsDto;
use gridflow_client::{ApiClient, ClientError, Download, ReportFile, safe_file_name};
use gridflow_core::{AssetCategory, Currency};
use gridflow_store::{BusinessSettings, OperationKind};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::dashboard::{RESIZE_DEBOUNCE, scene_items, tooltip_members};
use super::startup::{self, FormErrors};
use super::{Controller, Screen, UiError, handle_error};
use crate::files::{FilePicker, write_file};
use crate::help::HelpTopic;
use crate::sankey_view::SankeyScene;
use crate::{AppWindow, ReportChange, ReportColumn, ReportErrors, ReportKpi, ReportRow};
use crate::{ReportTable, Reports};

/// How many pixels of the PNG make one px of the drawing: a sharp picture for documents.
const PNG_SCALE: u32 = 2;

/// A report the screen shows, in the order of its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Report {
    IncomeStatement,
    Expenses,
    Sales,
    Vat,
    Inventory,
    Receivables,
    Payables,
    MoneyAccounts,
    FixedAssets,
}

impl Report {
    /// Every report, in the order of the screen's list.
    pub const ALL: [Report; 9] = [
        Report::IncomeStatement,
        Report::Expenses,
        Report::Sales,
        Report::Vat,
        Report::Inventory,
        Report::Receivables,
        Report::Payables,
        Report::MoneyAccounts,
        Report::FixedAssets,
    ];

    /// Whether the report covers a span of time or a date (and so takes "as of").
    pub fn kind(self) -> ReportKind {
        match self {
            Report::IncomeStatement | Report::Expenses | Report::Sales | Report::Vat => {
                ReportKind::Flow
            }
            Report::Inventory
            | Report::Receivables
            | Report::Payables
            | Report::MoneyAccounts
            | Report::FixedAssets => ReportKind::PointInTime,
        }
    }

    /// The PDF of the report.
    pub fn file(self) -> ReportFile {
        match self {
            Report::IncomeStatement => ReportFile::IncomeStatement,
            Report::Expenses => ReportFile::Expenses,
            Report::Sales => ReportFile::Sales,
            Report::Vat => ReportFile::Vat,
            Report::Inventory => ReportFile::Inventory,
            Report::Receivables => ReportFile::Receivables,
            Report::Payables => ReportFile::Payables,
            Report::MoneyAccounts => ReportFile::MoneyAccounts,
            Report::FixedAssets => ReportFile::FixedAssets,
        }
    }

    fn title(self) -> Label {
        match self {
            Report::IncomeStatement => Label::IncomeStatementTitle,
            Report::Expenses => Label::ExpensesTitle,
            Report::Sales => Label::SalesTitle,
            Report::Vat => Label::VatTitle,
            Report::Inventory => Label::InventoryTitle,
            Report::Receivables => Label::ReceivablesTitle,
            Report::Payables => Label::PayablesTitle,
            Report::MoneyAccounts => Label::MoneyAccountsTitle,
            Report::FixedAssets => Label::FixedAssetsTitle,
        }
    }

    /// The help topic that explains what the report shows, if any.
    pub fn topic(self) -> Option<HelpTopic> {
        match self {
            Report::IncomeStatement => Some(HelpTopic::ReadingTheSankey),
            Report::Vat => Some(HelpTopic::CashBasisVat),
            Report::Inventory => Some(HelpTopic::Shrinkage),
            Report::Receivables => Some(HelpTopic::Receivables),
            Report::Payables => Some(HelpTopic::Payables),
            Report::FixedAssets => Some(HelpTopic::Depreciation),
            Report::Expenses | Report::Sales | Report::MoneyAccounts => None,
        }
    }
}

/// The period form as typed. Only the fields of `kind` are read; `as_of` only for a
/// point-in-time report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodForm {
    pub kind: PeriodKind,
    pub year: String,
    /// The month, `1` to `12`.
    pub month: String,
    /// The fiscal quarter, `1` to `4`.
    pub quarter: String,
    /// `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
    pub compare: Compare,
    /// `None`: the business's report language.
    pub lang: Option<Lang>,
    /// `YYYY-MM-DD`; empty for the period's end (or today).
    pub as_of: String,
}

impl PeriodForm {
    /// The month of `today`, compared with the previous period and a year earlier.
    pub fn month_of(today: NaiveDate) -> PeriodForm {
        PeriodForm {
            kind: PeriodKind::Month,
            year: today.year().to_string(),
            month: today.month().to_string(),
            quarter: today.month().div_ceil(3).to_string(),
            from: String::new(),
            to: String::new(),
            compare: Compare::Both,
            lang: None,
            as_of: String::new(),
        }
    }

    /// The query of the form for a report of `kind`, checked with the API's own rules
    /// (`ReportQuery::resolve`) against the fiscal calendar of `settings` and `today`. Every
    /// problem is a field error; nothing is sent.
    pub fn to_query(
        &self,
        settings: &SettingsDto,
        today: NaiveDate,
        kind: ReportKind,
    ) -> Result<ReportQuery, FormErrors> {
        let mut errors = FormErrors::default();
        let mut query = ReportQuery {
            period: Some(self.kind),
            compare: Some(self.compare),
            lang: self.lang,
            ..ReportQuery::default()
        };
        let takes_year = self.kind != PeriodKind::Custom;
        if takes_year {
            query.year = number(&self.year, "year", &mut errors);
        }
        match self.kind {
            PeriodKind::Month => query.month = number(&self.month, "month", &mut errors),
            PeriodKind::Quarter => query.quarter = number(&self.quarter, "quarter", &mut errors),
            PeriodKind::Year => {}
            PeriodKind::Custom => {
                query.from = date(&self.from, "from", &mut errors);
                query.to = date(&self.to, "to", &mut errors);
            }
        }
        if kind == ReportKind::PointInTime {
            query.as_of = date(&self.as_of, "as_of", &mut errors);
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        match query.resolve(&business_settings(settings), today, kind) {
            Ok(_) => Ok(query),
            Err(ApiError::Validation(message)) => {
                let (field, code) = field_of(&message);
                errors.add(field, code);
                if field == "form" {
                    errors.add("form_detail", &message);
                }
                Err(errors)
            }
            Err(other) => {
                errors.add("form", "validation_error");
                errors.add("form_detail", &other.to_string());
                Err(errors)
            }
        }
    }
}

/// A whole number typed in `field`; empty is `None` (the API then says what is missing).
fn number<T: std::str::FromStr>(text: &str, field: &str, errors: &mut FormErrors) -> Option<T> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parsed = text.parse().ok();
    if parsed.is_none() {
        errors.add(field, "invalid_number");
    }
    parsed
}

/// A date typed in `field` as `YYYY-MM-DD`; empty is `None`.
fn date(text: &str, field: &str, errors: &mut FormErrors) -> Option<NaiveDate> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parsed = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
    if parsed.is_none() {
        errors.add(field, "invalid_date");
    }
    parsed
}

/// The settings `ReportQuery::resolve` reads: the fiscal calendar and the report language.
fn business_settings(dto: &SettingsDto) -> BusinessSettings {
    let mut settings = BusinessSettings::new(dto.business_name.clone(), dto.base_currency);
    settings.fiscal_year_start_month = dto.fiscal_year_start_month;
    settings.report_language = dto.report_language.clone();
    settings
}

/// The field and `Messages.field-error` code of a message of `ReportQuery::resolve`; `form` for
/// one that belongs to no field.
fn field_of(message: &str) -> (&'static str, &'static str) {
    const RULES: [(&str, &str, &str); 11] = [
        ("requires year", "year", "required"),
        ("year must be between", "year", "out_of_range"),
        ("requires month", "month", "required"),
        ("month must be between", "month", "out_of_range"),
        ("requires quarter", "quarter", "required"),
        ("quarter must be between", "quarter", "out_of_range"),
        ("requires from", "from", "required"),
        ("requires to", "to", "required"),
        ("from must not be after to", "to", "date_range"),
        ("at most five years", "to", "period_too_long"),
        ("as_of must be within", "as_of", "as_of_outside"),
    ];
    if message.contains("dates must be in the years") {
        return ("from", "out_of_range");
    }
    RULES
        .iter()
        .find(|(needle, _, _)| message.contains(needle))
        .map_or(("form", "validation_error"), |(_, field, code)| {
            (*field, *code)
        })
}

/// A report ready to show: its key figures, its tables (every category, also those the Sankey
/// groups into "Otros", D7) and its notes, all printed in the report's language.
#[derive(Debug, Clone)]
pub struct ReportView {
    pub report: Report,
    pub title: String,
    /// The period's name, or the date of a point-in-time report ("Al 31 de marzo de 2026").
    pub period: String,
    pub kpis: Vec<KpiCard>,
    pub tables: Vec<DataTable>,
    pub notes: Vec<String>,
    /// The income statement, for its Sankey.
    pub income: Option<IncomeStatementReport>,
}

/// Reads `report` for `query` and makes its view.
pub async fn load_report(
    client: &ApiClient,
    report: Report,
    query: &ReportQuery,
) -> Result<ReportView, ClientError> {
    match report {
        Report::IncomeStatement => income_view(client.income_statement(query).await?),
        Report::Expenses => expenses_view(&client.expenses_report(query).await?),
        Report::Sales => sales_view(&client.sales_report(query).await?),
        Report::Vat => vat_view(&client.vat_report(query).await?),
        Report::Inventory => inventory_view(&client.inventory_report(query).await?),
        Report::Receivables => open_items_view(&client.receivables_report(query).await?, report),
        Report::Payables => open_items_view(&client.payables_report(query).await?, report),
        Report::MoneyAccounts => money_view(&client.money_accounts_report(query).await?),
        Report::FixedAssets => assets_view(&client.fixed_assets_report(query).await?),
    }
}

/// Downloads the PDF `file` for `query` and saves it where the user chooses (`picker`, offered
/// the server's file name made safe). `None` when the user cancelled: nothing is written. A
/// server busy with other reports is the `server_busy` message (agent decision 2).
pub async fn download(
    client: &ApiClient,
    picker: Arc<dyn FilePicker>,
    file: ReportFile,
    query: &ReportQuery,
) -> Result<Option<PathBuf>, UiError> {
    let file = client
        .download_pdf(file, query)
        .await
        .map_err(|error| handle_error(&error))?;
    save(picker, file).await
}

/// [`download`] for the income statement's Sankey as a PNG.
pub async fn download_sankey_png(
    client: &ApiClient,
    picker: Arc<dyn FilePicker>,
    query: &ReportQuery,
) -> Result<Option<PathBuf>, UiError> {
    let file = client
        .sankey_png(query, PNG_SCALE)
        .await
        .map_err(|error| handle_error(&error))?;
    save(picker, file).await
}

fn file_error(error: impl std::fmt::Display) -> UiError {
    UiError::Message {
        code: "file".to_owned(),
        fallback: error.to_string(),
    }
}

/// Asks where to save `file` and writes it there, off the UI thread (the dialog waits for the
/// user).
async fn save(picker: Arc<dyn FilePicker>, file: Download) -> Result<Option<PathBuf>, UiError> {
    let name = safe_file_name(&file.file_name).unwrap_or_else(|| "report".to_owned());
    tokio::task::spawn_blocking(move || {
        let Some(path) = picker.save(&name) else {
            return Ok(None);
        };
        write_file(&path, &file.bytes).map_err(file_error)?;
        Ok(Some(path))
    })
    .await
    .map_err(file_error)?
}

/// Prints a report's amounts in its language and currency.
struct Printer {
    lang: Lang,
    base: Currency,
}

impl Printer {
    fn new(lang: Lang, currency: &str) -> Result<Printer, ClientError> {
        let base = parse_currency(currency)?;
        Ok(Printer { lang, base })
    }

    fn text(&self, label: Label) -> String {
        text(self.lang, label).to_owned()
    }

    fn money(&self, amount: i64) -> String {
        format::money(amount, self.base, self.lang)
    }

    fn share(bp: Option<i64>) -> String {
        bp.map_or_else(|| "—".to_owned(), format::percent_bp)
    }

    fn card(&self, label: String, amount: i64) -> KpiCard {
        KpiCard {
            label,
            amount: self.money(amount),
            negative: amount < 0,
            margin: None,
            changes: Vec::new(),
        }
    }

    /// "Al 31 de marzo de 2026" / "As of March 31, 2026".
    fn as_of(&self, date: NaiveDate) -> String {
        upper_first(&format!(
            "{} {}",
            text(self.lang, Label::PdfAsOf),
            format::date(date, self.lang)
        ))
    }

    fn column(&self, label: Label, align: Align) -> TableColumn {
        column(self.text(label), align)
    }

    /// `rows`, or one row that says there is nothing, then `total` if any.
    fn table(
        &self,
        title: String,
        columns: Vec<TableColumn>,
        mut rows: Vec<TableRow>,
        total: Option<Vec<String>>,
    ) -> DataTable {
        if rows.is_empty() {
            let mut cells = vec![String::new(); columns.len()];
            cells[0] = self.text(Label::NoData);
            rows.push(row(RowKind::Informative, cells));
        }
        if let Some(cells) = total {
            rows.push(row(RowKind::Total, cells));
        }
        DataTable {
            title,
            columns,
            rows,
            compact: false,
        }
    }
}

fn parse_currency(code: &str) -> Result<Currency, ClientError> {
    Currency::parse(code).map_err(|_| ClientError::Decode(format!("unknown currency {code:?}")))
}

fn column(title: String, align: Align) -> TableColumn {
    TableColumn {
        title,
        width: 0,
        align,
    }
}

fn row(kind: RowKind, cells: Vec<String>) -> TableRow {
    TableRow { kind, cells }
}

fn upper_first(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn short_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

fn total_of(mut amounts: impl Iterator<Item = i64>) -> Result<i64, ClientError> {
    amounts.try_fold(0i64, |total, amount| {
        total
            .checked_add(amount)
            .ok_or_else(|| ClientError::Decode("a report total overflows".to_owned()))
    })
}

fn note_texts(lang: Lang, keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| Note::from_key(key))
        .map(|note| text(lang, note.label()).to_owned())
        .collect()
}

/// A statement table as a table with a label column.
fn money_table(title: String, table: MoneyTable) -> DataTable {
    let columns = table
        .header
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let align = if index == 0 {
                Align::Left
            } else {
                Align::Right
            };
            column(title, align)
        })
        .collect();
    let rows = table
        .rows
        .into_iter()
        .map(|money| {
            let mut cells = vec![money.label];
            cells.extend(money.values);
            row(money.kind, cells)
        })
        .collect();
    DataTable {
        title,
        columns,
        rows,
        compact: false,
    }
}

fn comparison_periods<'a>(
    previous: &'a Option<PeriodDto>,
    last_year: &'a Option<PeriodDto>,
) -> Vec<&'a PeriodDto> {
    [previous, last_year].into_iter().flatten().collect()
}

fn income_view(report: IncomeStatementReport) -> Result<ReportView, ClientError> {
    let printer = Printer::new(report.lang, &report.currency)?;
    let notes: Vec<Note> = report
        .notes
        .iter()
        .filter_map(|key| Note::from_key(key))
        .collect();
    Ok(ReportView {
        report: Report::IncomeStatement,
        title: printer.text(Label::IncomeStatementTitle),
        period: report.period.label.clone(),
        kpis: kpi_cards(&report, printer.base),
        tables: vec![money_table(
            printer.text(Label::IncomeStatementTitle),
            statement_table(&report, printer.base),
        )],
        notes: pdf_notes(&report, &notes),
        income: Some(report),
    })
}

fn expenses_view(report: &ExpensesReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let mut columns = vec![
        p.column(Label::ColumnItem, Align::Left),
        p.column(Label::ColumnAmount, Align::Right),
        p.column(Label::ColumnShareOfTotal, Align::Right),
    ];
    for period in comparison_periods(&report.previous_period, &report.last_year_period) {
        columns.push(column(period.label.clone(), Align::Right));
    }
    let cells = |label: &str, amount: i64, share: String, others: [&Option<ChangeDto>; 2]| {
        let mut cells = vec![label.to_owned(), p.money(amount), share];
        cells.extend(others.into_iter().flatten().map(|c| p.money(c.amount)));
        cells
    };
    let mut rows = Vec::new();
    for level in &report.levels {
        rows.push(row(
            RowKind::Section,
            cells(
                &level.label,
                level.total,
                Printer::share(level.share_bp),
                [&level.previous, &level.last_year],
            ),
        ));
        for line in &level.lines {
            rows.push(row(
                RowKind::Line,
                cells(
                    &line.label,
                    line.amount,
                    Printer::share(line.share_bp),
                    [&line.previous, &line.last_year],
                ),
            ));
        }
    }
    let whole = if report.total > 0 {
        format::percent_bp(10_000)
    } else {
        "—".to_owned()
    };
    let total_label = p.text(Label::TotalExpenses);
    let total = cells(
        &total_label,
        report.total,
        whole,
        [&report.previous, &report.last_year],
    );
    let mut card = p.card(total_label, report.total);
    card.changes = kpi_changes(
        p.lang,
        report.previous.as_ref(),
        report.last_year.as_ref(),
        Better::Lower,
    );
    Ok(ReportView {
        report: Report::Expenses,
        title: p.text(Label::ExpensesTitle),
        period: report.period.label.clone(),
        kpis: vec![card],
        tables: vec![p.table(p.text(Label::PdfByLevel), columns, rows, Some(total))],
        notes: note_texts(p.lang, &report.notes),
        income: None,
    })
}

fn sales_table(
    p: &Printer,
    (title, name): (Label, Label),
    rows: &[SalesRowDto],
    totals: &SalesTotalsDto,
    periods: &[&PeriodDto],
) -> DataTable {
    let mut columns = vec![
        p.column(name, Align::Left),
        p.column(Label::ColumnQuantity, Align::Right),
        p.column(Label::Revenue, Align::Right),
        p.column(Label::ColumnCost, Align::Right),
        p.column(Label::GrossProfit, Align::Right),
        p.column(Label::ColumnMargin, Align::Right),
    ];
    for period in periods {
        columns.push(column(format!("vs. {}", period.label), Align::Right));
    }
    let changes = |previous: &Option<ChangeDto>, last_year: &Option<ChangeDto>| {
        [previous, last_year]
            .into_iter()
            .flatten()
            .map(change_cell)
            .collect::<Vec<_>>()
    };
    let items = rows
        .iter()
        .map(|sales| {
            let mut cells = vec![
                sales.name.clone(),
                sales.quantity.to_string(),
                p.money(sales.revenue),
                p.money(sales.cost),
                p.money(sales.gross_profit),
                Printer::share(sales.margin_bp),
            ];
            cells.extend(changes(&sales.previous, &sales.last_year));
            row(RowKind::Item, cells)
        })
        .collect();
    let mut total = vec![
        p.text(Label::Totals),
        String::new(),
        p.money(totals.revenue),
        p.money(totals.cost),
        p.money(totals.gross_profit),
        Printer::share(totals.margin_bp),
    ];
    total.extend(changes(&totals.previous, &totals.last_year));
    p.table(p.text(title), columns, items, Some(total))
}

fn sales_view(report: &SalesReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let totals = &report.totals;
    let mut revenue = p.card(p.text(Label::Revenue), totals.revenue);
    revenue.changes = kpi_changes(
        p.lang,
        totals.previous.as_ref(),
        totals.last_year.as_ref(),
        Better::Higher,
    );
    let cost = p.card(p.text(Label::CostOfSales), totals.cost);
    let mut gross = p.card(p.text(Label::GrossProfit), totals.gross_profit);
    gross.margin = totals.margin_bp.map(|bp| {
        format!(
            "{} {}",
            text(p.lang, Label::ColumnMargin),
            format::percent_bp(bp)
        )
    });
    let periods = comparison_periods(&report.previous_period, &report.last_year_period);
    Ok(ReportView {
        report: Report::Sales,
        title: p.text(Label::SalesTitle),
        period: report.period.label.clone(),
        kpis: vec![revenue, cost, gross],
        tables: vec![
            sales_table(
                &p,
                (Label::PdfByCategory, Label::ColumnCategory),
                &report.by_category,
                totals,
                &periods,
            ),
            sales_table(
                &p,
                (Label::PdfByProduct, Label::ColumnProduct),
                &report.by_product,
                totals,
                &periods,
            ),
        ],
        notes: Vec::new(),
        income: None,
    })
}

fn vat_view(report: &VatReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let mut net = p.card(report.net_label.clone(), report.net);
    net.amount = p.money(report.net.abs());
    net.negative = false;
    net.changes = kpi_changes(
        p.lang,
        report.previous.as_ref(),
        report.last_year.as_ref(),
        Better::Neither,
    );
    let kpis = vec![
        p.card(p.text(Label::VatOutputCollected), report.output_collected),
        p.card(p.text(Label::VatInputPaid), report.input_paid),
        net,
    ];
    let columns = vec![
        p.column(Label::ColumnMonth, Align::Left),
        p.column(Label::VatOutputCollected, Align::Right),
        p.column(Label::VatInputPaid, Align::Right),
        p.column(Label::ColumnNet, Align::Right),
        p.column(Label::ColumnStatus, Align::Left),
    ];
    let months = report
        .months
        .iter()
        .map(|month| {
            row(
                RowKind::Item,
                vec![
                    month.period.label.clone(),
                    p.money(month.output_collected),
                    p.money(month.input_paid),
                    p.money(month.net),
                    month.net_label.clone(),
                ],
            )
        })
        .collect();
    let total = vec![
        p.text(Label::Totals),
        p.money(report.output_collected),
        p.money(report.input_paid),
        p.money(report.net),
        report.net_label.clone(),
    ];
    let pending = vec![
        row(
            RowKind::Item,
            vec![
                p.text(Label::VatOutputPending),
                p.money(report.output_pending),
            ],
        ),
        row(
            RowKind::Item,
            vec![
                p.text(Label::VatInputPending),
                p.money(report.input_pending),
            ],
        ),
    ];
    Ok(ReportView {
        report: Report::Vat,
        title: p.text(Label::VatTitle),
        period: report.period.label.clone(),
        kpis,
        tables: vec![
            p.table(p.text(Label::PdfByMonth), columns, months, Some(total)),
            p.table(
                p.text(Label::PdfPending),
                vec![
                    p.column(Label::ColumnItem, Align::Left),
                    p.column(Label::ColumnAmount, Align::Right),
                ],
                pending,
                None,
            ),
        ],
        notes: Vec::new(),
        income: None,
    })
}

fn inventory_view(report: &InventoryReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let mut value = p.card(p.text(Label::InventoryValue), report.total_value);
    if let Some(previous) = report.previous_total_value {
        value.changes = kpi_changes(
            p.lang,
            Some(&change(report.total_value, previous)),
            None,
            Better::Neither,
        );
    }
    let shrinkage = &report.shrinkage;
    let stock = report
        .rows
        .iter()
        .map(|stock| {
            row(
                RowKind::Item,
                vec![
                    stock.name.clone(),
                    stock.sku.clone().unwrap_or_else(|| "—".to_owned()),
                    stock.on_hand.to_string(),
                    stock
                        .unit_cost
                        .map_or_else(|| "—".to_owned(), |cost| p.money(cost)),
                    p.money(stock.value),
                ],
            )
        })
        .collect();
    let mut tables = vec![
        p.table(
            p.text(Label::PdfStock),
            vec![
                p.column(Label::ColumnProduct, Align::Left),
                p.column(Label::ColumnSku, Align::Left),
                p.column(Label::ColumnOnHand, Align::Right),
                p.column(Label::ColumnUnitCost, Align::Right),
                p.column(Label::ColumnValue, Align::Right),
            ],
            stock,
            Some(vec![
                p.text(Label::Totals),
                String::new(),
                String::new(),
                String::new(),
                p.money(report.total_value),
            ]),
        ),
        p.table(
            format!("{} · {}", shrinkage.label, report.period.label),
            vec![
                p.column(Label::ColumnProduct, Align::Left),
                p.column(Label::ColumnQuantity, Align::Right),
                p.column(Label::ColumnAmount, Align::Right),
            ],
            shrinkage
                .rows
                .iter()
                .map(|lost| {
                    row(
                        RowKind::Item,
                        vec![
                            lost.name.clone(),
                            lost.quantity.to_string(),
                            p.money(lost.amount),
                        ],
                    )
                })
                .collect(),
            Some(vec![
                p.text(Label::Totals),
                String::new(),
                p.money(shrinkage.total),
            ]),
        ),
    ];
    if !shrinkage.unclassified.is_empty() {
        tables.push(
            p.table(
                shrinkage.unclassified_label.clone(),
                vec![
                    p.column(Label::ColumnDate, Align::Left),
                    p.column(Label::ColumnProduct, Align::Left),
                    p.column(Label::ColumnQuantity, Align::Right),
                    p.column(Label::ColumnCostOut, Align::Right),
                    p.column(Label::ColumnValueIn, Align::Right),
                ],
                shrinkage
                    .unclassified
                    .iter()
                    .map(|line| {
                        row(
                            RowKind::Item,
                            vec![
                                short_date(line.date),
                                line.name.clone(),
                                line.quantity.to_string(),
                                p.money(line.cost_out),
                                p.money(line.value_in),
                            ],
                        )
                    })
                    .collect(),
                None,
            ),
        );
    }
    Ok(ReportView {
        report: Report::Inventory,
        title: p.text(Label::InventoryTitle),
        period: p.as_of(report.as_of),
        kpis: vec![value, p.card(shrinkage.label.clone(), shrinkage.total)],
        tables,
        notes: Vec::new(),
        income: None,
    })
}

fn open_items_view(report: &OpenItemsReport, kind: Report) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let buckets = report
        .buckets
        .iter()
        .map(|bucket| {
            row(
                RowKind::Item,
                vec![
                    bucket.label.clone(),
                    bucket.items.to_string(),
                    p.money(bucket.amount),
                ],
            )
        })
        .collect();
    let items = total_of(report.buckets.iter().map(|bucket| bucket.items))?;
    let mut contact_columns = vec![p.column(Label::ColumnContact, Align::Left)];
    for bucket in &report.buckets {
        contact_columns.push(column(bucket.label.clone(), Align::Right));
    }
    contact_columns.push(p.column(Label::TotalOutstanding, Align::Right));
    let contacts = report
        .contacts
        .iter()
        .map(|contact| {
            let mut cells = vec![contact.contact.clone()];
            cells.extend(contact.buckets.iter().map(|b| p.money(b.amount)));
            cells.push(p.money(contact.total));
            row(RowKind::Item, cells)
        })
        .collect();
    let mut contacts_total = vec![p.text(Label::Totals)];
    contacts_total.extend(report.buckets.iter().map(|b| p.money(b.amount)));
    contacts_total.push(p.money(report.total));
    let mut open = Vec::with_capacity(report.rows.len());
    for item in &report.rows {
        let own = parse_currency(&item.currency)?;
        open.push(row(
            RowKind::Item,
            vec![
                item.contact
                    .clone()
                    .unwrap_or_else(|| p.text(Label::NoContact)),
                short_date(item.document_date),
                item.due_date.map_or_else(|| "—".to_owned(), short_date),
                item.days_overdue
                    .map_or_else(|| "—".to_owned(), |days| days.to_string()),
                item.currency.clone(),
                format::money(item.outstanding, own, p.lang),
                p.money(item.outstanding_base),
            ],
        ));
    }
    let open_columns = vec![
        p.column(Label::ColumnContact, Align::Left),
        p.column(Label::ColumnDate, Align::Left),
        p.column(Label::ColumnDueDate, Align::Left),
        p.column(Label::ColumnDaysOverdue, Align::Right),
        p.column(Label::ColumnCurrency, Align::Left),
        p.column(Label::ColumnOutstanding, Align::Right),
        p.column(Label::ColumnOutstandingBase, Align::Right),
    ];
    let mut open_total = vec![String::new(); open_columns.len()];
    open_total[0] = p.text(Label::Totals);
    open_total[open_columns.len() - 1] = p.money(report.total);
    Ok(ReportView {
        report: kind,
        title: p.text(kind.title()),
        period: p.as_of(report.as_of),
        kpis: vec![p.card(p.text(Label::TotalOutstanding), report.total)],
        tables: vec![
            p.table(
                p.text(Label::PdfByAgeing),
                vec![
                    p.column(Label::ColumnAgeing, Align::Left),
                    p.column(Label::ColumnItems, Align::Right),
                    p.column(Label::ColumnAmount, Align::Right),
                ],
                buckets,
                Some(vec![
                    p.text(Label::Totals),
                    items.to_string(),
                    p.money(report.total),
                ]),
            ),
            p.table(
                p.text(Label::PdfByContact),
                contact_columns,
                contacts,
                Some(contacts_total),
            ),
            p.table(
                p.text(Label::PdfOpenItems),
                open_columns,
                open,
                Some(open_total),
            ),
        ],
        notes: Vec::new(),
        income: None,
    })
}

fn money_view(report: &MoneyAccountsReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let mut balances = Vec::with_capacity(report.accounts.len());
    let mut tables = Vec::new();
    for account in &report.accounts {
        let own = parse_currency(&account.currency)?;
        let money = |amount| format::money(amount, own, p.lang);
        balances.push(row(
            RowKind::Item,
            vec![
                account.name.clone(),
                account.currency.clone(),
                money(account.opening),
                money(account.inflows),
                money(account.outflows),
                money(account.closing),
                p.money(account.closing_base),
            ],
        ));
        if account.movements.is_empty() {
            continue;
        }
        let movements = account
            .movements
            .iter()
            .map(|movement| {
                let kind = OperationKind::from_key(&movement.kind).map_or_else(
                    || movement.kind.clone(),
                    |kind| p.text(operation_kind_label(kind)),
                );
                row(
                    RowKind::Item,
                    vec![
                        short_date(movement.date),
                        kind,
                        movement.memo.clone(),
                        money(movement.amount),
                    ],
                )
            })
            .collect();
        tables.push(p.table(
            format!("{} · {}", p.text(Label::PdfMovements), account.name),
            vec![
                p.column(Label::ColumnDate, Align::Left),
                p.column(Label::ColumnKind, Align::Left),
                p.column(Label::ColumnMemo, Align::Left),
                p.column(Label::ColumnAmount, Align::Right),
            ],
            movements,
            None,
        ));
    }
    let columns = vec![
        p.column(Label::ColumnAccount, Align::Left),
        p.column(Label::ColumnCurrency, Align::Left),
        p.column(Label::ColumnOpening, Align::Right),
        p.column(Label::ColumnInflows, Align::Right),
        p.column(Label::ColumnOutflows, Align::Right),
        p.column(Label::ColumnClosing, Align::Right),
        p.column(Label::ColumnClosingBase, Align::Right),
    ];
    let mut total = vec![String::new(); columns.len()];
    total[0] = p.text(Label::Totals);
    total[columns.len() - 1] = p.money(total_of(
        report.accounts.iter().map(|account| account.closing_base),
    )?);
    tables.insert(
        0,
        p.table(p.text(Label::PdfBalances), columns, balances, Some(total)),
    );
    let mut notes = Vec::new();
    if report.movements_truncated {
        notes.push(p.text(Label::NoteMovementsTruncated));
    }
    Ok(ReportView {
        report: Report::MoneyAccounts,
        title: p.text(Label::MoneyAccountsTitle),
        period: report.period.label.clone(),
        kpis: Vec::new(),
        tables,
        notes,
        income: None,
    })
}

/// A disposed asset is no longer held: it is left out of the cost, accumulated depreciation and
/// book value totals and shows no book value, as in the PDF; its depreciation of the period
/// still counts.
fn assets_view(report: &FixedAssetsReport) -> Result<ReportView, ClientError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let disposed = |status: &str| status == AssetState::Disposed.key();
    let held = || report.rows.iter().filter(|asset| !disposed(&asset.status));
    let cost = total_of(held().map(|a| a.cost))?;
    let accumulated = total_of(held().map(|a| a.accumulated))?;
    let book_value = total_of(held().map(|a| a.book_value))?;
    let in_period = total_of(report.rows.iter().map(|a| a.depreciation_in_period))?;
    let rows = report
        .rows
        .iter()
        .map(|asset| {
            let category = AssetCategory::from_key(&asset.category).map_or_else(
                || asset.category.clone(),
                |category| p.text(asset_category_label(category)),
            );
            row(
                RowKind::Item,
                vec![
                    asset.name.clone(),
                    category,
                    short_date(asset.acquired_on),
                    p.money(asset.cost),
                    p.money(asset.accumulated),
                    if disposed(&asset.status) {
                        "—".to_owned()
                    } else {
                        p.money(asset.book_value)
                    },
                    p.money(asset.depreciation_in_period),
                    asset.status_label.clone(),
                ],
            )
        })
        .collect();
    let columns = vec![
        p.column(Label::ColumnFixedAsset, Align::Left),
        p.column(Label::ColumnCategory, Align::Left),
        p.column(Label::ColumnAcquired, Align::Left),
        p.column(Label::ColumnCost, Align::Right),
        p.column(Label::ColumnAccumulated, Align::Right),
        p.column(Label::ColumnBookValue, Align::Right),
        p.column(Label::ColumnDepreciationInPeriod, Align::Right),
        p.column(Label::ColumnStatus, Align::Left),
    ];
    let total = vec![
        p.text(Label::Totals),
        String::new(),
        String::new(),
        p.money(cost),
        p.money(accumulated),
        p.money(book_value),
        p.money(in_period),
        String::new(),
    ];
    Ok(ReportView {
        report: Report::FixedAssets,
        title: p.text(Label::FixedAssetsTitle),
        period: p.as_of(report.as_of),
        kpis: vec![
            p.card(p.text(Label::TotalCost), cost),
            p.card(p.text(Label::ColumnAccumulated), accumulated),
            p.card(p.text(Label::ColumnBookValue), book_value),
            p.card(p.text(Label::ColumnDepreciationInPeriod), in_period),
        ],
        tables: vec![p.table(p.as_of(report.as_of), columns, rows, Some(total))],
        notes: Vec::new(),
        income: None,
    })
}

/// What the report screen loaded.
#[derive(Debug, Default)]
pub(super) struct ReportData {
    /// The screen was opened since the last sign-in.
    shown: bool,
    /// The period form holds its first values (the current month).
    filled: bool,
    /// Counts loads: an older one is dropped.
    generation: u64,
    view: Option<ReportView>,
    /// The size of the Sankey widget, in whole pixels.
    size: (u32, u32),
    scene: Option<SankeyScene>,
}

/// What a download button asks for.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// The PDF of the report on screen.
    Pdf,
    /// Every report in one PDF.
    Package,
    /// The income statement's Sankey as a PNG.
    Png,
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn row_kind_key(kind: RowKind) -> &'static str {
    match kind {
        RowKind::Section => "section",
        RowKind::Line => "line",
        RowKind::Subtotal => "subtotal",
        RowKind::Total => "total",
        RowKind::Estimate => "estimate",
        RowKind::Informative => "informative",
        RowKind::Item => "item",
    }
}

fn kpi_item(card: &KpiCard) -> ReportKpi {
    ReportKpi {
        label: card.label.as_str().into(),
        amount: card.amount.as_str().into(),
        negative: card.negative,
        margin: card.margin.clone().unwrap_or_default().into(),
        changes: model(
            card.changes
                .iter()
                .map(|change| ReportChange {
                    arrow: change.arrow.into(),
                    change: change.change.as_str().into(),
                    tone: change.tone.into(),
                    against: change.against.as_str().into(),
                })
                .collect(),
        ),
    }
}

fn table_item(table: &DataTable) -> ReportTable {
    ReportTable {
        title: table.title.as_str().into(),
        columns: model(
            table
                .columns
                .iter()
                .map(|column| ReportColumn {
                    title: column.title.as_str().into(),
                    right: column.align == Align::Right,
                })
                .collect(),
        ),
        rows: model(
            table
                .rows
                .iter()
                .map(|row| ReportRow {
                    kind: row_kind_key(row.kind).into(),
                    cells: model(row.cells.iter().map(SharedString::from).collect()),
                })
                .collect(),
        ),
    }
}

fn report_errors(errors: &FormErrors) -> ReportErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    ReportErrors {
        year: get("year"),
        month: get("month"),
        quarter: get("quarter"),
        from: get("from"),
        to: get("to"),
        as_of: get("as_of"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

/// The report and the period form as the screen holds them. "Same as the app" is the app's
/// language.
fn read_form(app: &AppWindow) -> (Report, PeriodForm) {
    let screen = app.global::<Reports>();
    let report = usize::try_from(screen.get_report_index())
        .ok()
        .and_then(|index| Report::ALL.get(index).copied())
        .unwrap_or(Report::IncomeStatement);
    let kind = match screen.get_period_index() {
        1 => PeriodKind::Quarter,
        2 => PeriodKind::Year,
        3 => PeriodKind::Custom,
        _ => PeriodKind::Month,
    };
    let compare = match screen.get_compare_index() {
        1 => Compare::Previous,
        2 => Compare::LastYear,
        3 => Compare::None,
        _ => Compare::Both,
    };
    let lang = match screen.get_language_index() {
        1 => Lang::Es,
        2 => Lang::En,
        _ => super::dashboard::ui_lang(app),
    };
    let form = PeriodForm {
        kind,
        year: screen.get_year().into(),
        month: (screen.get_month_index() + 1).to_string(),
        quarter: (screen.get_quarter_index() + 1).to_string(),
        from: screen.get_from().into(),
        to: screen.get_to().into(),
        compare,
        lang: Some(lang),
        as_of: screen.get_as_of().into(),
    };
    (report, form)
}

/// Puts `form`'s period on screen.
fn fill_form(app: &AppWindow, form: &PeriodForm) {
    let screen = app.global::<Reports>();
    let index = |text: &str| text.parse::<i32>().map_or(0, |value| value - 1);
    screen.set_period_index(0);
    screen.set_year(form.year.as_str().into());
    screen.set_month_index(index(&form.month));
    screen.set_quarter_index(index(&form.quarter));
    screen.set_from("".into());
    screen.set_to("".into());
    screen.set_as_of("".into());
    screen.set_compare_index(0);
    screen.set_language_index(0);
}

impl Controller {
    /// Sets the dialogs that ask where to save and what to open (tests use a `FakePicker`).
    pub fn set_file_picker(&self, picker: Arc<dyn FilePicker>) {
        self.lock().picker = picker;
    }

    pub(super) fn wire_reports(&self, app: &AppWindow) {
        let screen = app.global::<Reports>();
        let this = self.clone();
        screen.on_report_changed(move || {
            this.with_window(|app| this.report_chosen(app));
            this.load_reports();
        });
        let this = self.clone();
        screen.on_show(move || this.load_reports());
        let this = self.clone();
        screen.on_download_pdf(move || this.download_target(Target::Pdf));
        let this = self.clone();
        screen.on_download_package(move || this.download_target(Target::Package));
        let this = self.clone();
        screen.on_download_png(move || this.download_target(Target::Png));
        let this = self.clone();
        screen.on_hover(move |x, y| this.hover_reports(x, y));
        // The timer lives on the UI thread with the callback; each size change restarts it.
        let timer = Rc::new(slint::Timer::default());
        let this = self.clone();
        screen.on_resized(move |width, height| {
            let size = (
                super::dashboard::whole_px(width),
                super::dashboard::whole_px(height),
            );
            let this = this.clone();
            timer.start(slint::TimerMode::SingleShot, RESIZE_DEBOUNCE, move || {
                this.resize_reports(size);
            });
        });
    }

    /// The shell opened the screen `key`: the first time after a sign-in the form takes the
    /// current month; the report is read again (other screens may have recorded operations).
    pub(super) fn open_reports(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Reports) {
            return;
        }
        let fill = {
            let mut inner = self.lock();
            inner.reports.shown = true;
            !std::mem::replace(&mut inner.reports.filled, true)
        };
        self.with_window(|app| {
            if fill {
                fill_form(app, &PeriodForm::month_of(super::dashboard::today_date()));
            }
            self.report_chosen(app);
        });
        self.load_reports();
    }

    /// Another screen opened: a load still running is dropped.
    pub(super) fn leave_reports(&self) {
        self.lock().reports.generation += 1;
        self.with_window(|app| {
            let screen = app.global::<Reports>();
            screen.set_loading(false);
            screen.set_tooltip_visible(false);
        });
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_reports(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.reports;
            *data = ReportData {
                generation: data.generation + 1,
                size: data.size,
                ..ReportData::default()
            };
        }
        let screen = app.global::<Reports>();
        screen.set_report_index(0);
        screen.set_errors(ReportErrors::default());
        screen.set_loading(false);
        screen.set_downloading(false);
        screen.set_saved_path("".into());
        self.clear_report(app);
    }

    /// The language changed: a report shown in the app's language is read again in it.
    pub(super) fn render_reports(&self, app: &AppWindow) {
        let shown = self.lock().reports.shown;
        if shown
            && Screen::from_key(&app.get_current_screen()) == Some(Screen::Reports)
            && app.global::<Reports>().get_language_index() == 0
        {
            self.load_reports();
        }
    }

    /// The report changed: the "as of" field and the help follow it.
    fn report_chosen(&self, app: &AppWindow) {
        let (report, _) = read_form(app);
        let screen = app.global::<Reports>();
        screen.set_point_in_time(report.kind() == ReportKind::PointInTime);
        screen.set_topic(
            report
                .topic()
                .map(HelpTopic::key)
                .unwrap_or_default()
                .into(),
        );
    }

    fn clear_report(&self, app: &AppWindow) {
        let screen = app.global::<Reports>();
        screen.set_loaded(false);
        screen.set_title("".into());
        screen.set_period("".into());
        screen.set_kpis(ModelRc::default());
        screen.set_tables(ModelRc::default());
        screen.set_notes(ModelRc::default());
        screen.set_has_sankey(false);
        screen.set_sankey_message("".into());
        self.render_report_scene(app);
    }

    /// The query of the form for a report of `kind`, or the form's errors on screen.
    fn report_query(&self, app: &AppWindow, kind: Option<ReportKind>) -> Option<ReportQuery> {
        let (report, form) = read_form(app);
        let result = {
            let inner = self.lock();
            form.to_query(
                &inner.session.as_ref()?.settings,
                super::dashboard::today_date(),
                kind.unwrap_or(report.kind()),
            )
        };
        let screen = app.global::<Reports>();
        match result {
            Ok(query) => {
                screen.set_errors(ReportErrors::default());
                Some(query)
            }
            Err(errors) => {
                screen.set_errors(report_errors(&errors));
                None
            }
        }
    }

    fn load_reports(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let (report, _) = read_form(&app);
        let Some(query) = self.report_query(&app, None) else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.reports.generation += 1;
            inner.reports.generation
        };
        let screen = app.global::<Reports>();
        screen.set_loading(true);
        screen.set_saved_path("".into());
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                load_report(&client, report, &query).await.map_err(|error| {
                    super::resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().reports.generation != generation {
                    return;
                }
                this.with_window(|app| app.global::<Reports>().set_loading(false));
                match result {
                    Ok(view) => {
                        this.lock().reports.view = Some(view);
                        this.with_window(|app| this.show_report(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    fn show_report(&self, app: &AppWindow) {
        let screen = app.global::<Reports>();
        let (title, period, kpis, tables, notes, sankey) = {
            let inner = self.lock();
            let Some(view) = inner.reports.view.as_ref() else {
                return;
            };
            (
                view.title.clone(),
                view.period.clone(),
                view.kpis.iter().map(kpi_item).collect::<Vec<_>>(),
                view.tables.iter().map(table_item).collect::<Vec<_>>(),
                view.notes
                    .iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
                view.income.is_some(),
            )
        };
        screen.set_title(title.into());
        screen.set_period(period.into());
        screen.set_kpis(model(kpis));
        screen.set_tables(model(tables));
        screen.set_notes(model(notes));
        screen.set_has_sankey(sankey);
        screen.set_loaded(true);
        self.rebuild_report_scene(app);
    }

    fn resize_reports(&self, size: (u32, u32)) {
        {
            let mut inner = self.lock();
            if inner.reports.size == size {
                return;
            }
            inner.reports.size = size;
        }
        self.with_window(|app| self.rebuild_report_scene(app));
    }

    /// Lays the income statement's Sankey out at the widget's size, as the dashboard does.
    fn rebuild_report_scene(&self, app: &AppWindow) {
        let message = {
            let mut inner = self.lock();
            let data = &mut inner.reports;
            let (width, height) = data.size;
            data.scene = None;
            match data.view.as_ref().and_then(|view| view.income.as_ref()) {
                None => "",
                Some(report) => match super::dashboard::sankey_message(report) {
                    Some(message) => message,
                    None if width == 0 || height == 0 => "",
                    None => match SankeyScene::build(report, width, height) {
                        Ok(scene) => {
                            data.scene = Some(scene);
                            ""
                        }
                        Err(error) => {
                            tracing::debug!(%error, "the report's Sankey does not fit");
                            "too_small"
                        }
                    },
                },
            }
        };
        app.global::<Reports>().set_sankey_message(message.into());
        self.render_report_scene(app);
    }

    fn render_report_scene(&self, app: &AppWindow) {
        let screen = app.global::<Reports>();
        screen.set_tooltip_visible(false);
        let inner = self.lock();
        let Some(scene) = inner.reports.scene.as_ref() else {
            drop(inner);
            screen.set_scene_width(0.0);
            screen.set_scene_height(0.0);
            screen.set_bands(ModelRc::default());
            screen.set_nodes(ModelRc::default());
            screen.set_labels(ModelRc::default());
            return;
        };
        let (bands, nodes, labels) = scene_items(scene);
        let (width, height, label_height) = (scene.width, scene.height, scene.label_height);
        drop(inner);
        screen.set_scene_width(width);
        screen.set_scene_height(height);
        screen.set_label_height(label_height);
        screen.set_bands(bands);
        screen.set_nodes(nodes);
        screen.set_labels(labels);
    }

    fn hover_reports(&self, x: f32, y: f32) {
        let tooltip = self
            .lock()
            .reports
            .scene
            .as_ref()
            .and_then(|scene| scene.hover(x, y));
        self.with_window(|app| {
            let screen = app.global::<Reports>();
            let Some(tooltip) = tooltip else {
                screen.set_tooltip_visible(false);
                return;
            };
            screen.set_tooltip_title(tooltip.title.into());
            screen.set_tooltip_amount(tooltip.amount.into());
            screen.set_tooltip_share(tooltip.share_of_revenue.unwrap_or_default().into());
            screen.set_tooltip_members(tooltip_members(tooltip.members));
            screen.set_tooltip_x(x);
            screen.set_tooltip_y(y);
            screen.set_tooltip_visible(true);
        });
    }

    /// Downloads `target` for the form's period and saves it where the user chooses. The save
    /// dialog runs off the UI thread.
    fn download_target(&self, target: Target) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let (report, _) = read_form(&app);
        let kind = match target {
            Target::Pdf => None,
            Target::Package | Target::Png => Some(ReportKind::Flow),
        };
        let Some(query) = self.report_query(&app, kind) else {
            return;
        };
        let screen = app.global::<Reports>();
        screen.set_downloading(true);
        screen.set_saved_path("".into());
        let picker = self.lock().picker.clone();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let saved = match target {
                    Target::Pdf => download(&client, picker, report.file(), &query).await,
                    Target::Package => download(&client, picker, ReportFile::Package, &query).await,
                    Target::Png => download_sankey_png(&client, picker, &query).await,
                };
                if saved == Err(UiError::SessionEnded)
                    && let Some(token) = used_token
                {
                    startup::forget_session(secrets.as_ref(), &mode, &token);
                }
                saved
            },
            move |saved| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.global::<Reports>().set_downloading(false));
                match saved {
                    Ok(Some(path)) => this.with_window(|app| {
                        app.global::<Reports>()
                            .set_saved_path(path.display().to_string().into());
                    }),
                    Ok(None) => {}
                    Err(error) => this.fail(error),
                }
            },
        );
    }
}
