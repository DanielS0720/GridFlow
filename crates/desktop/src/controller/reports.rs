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
use gridflow_api::reports::i18n::{Label, Lang, text};
use gridflow_api::reports::pdf::{
    Align, DataTable, KpiCard, MoneyTable, RowKind, TableColumn, TableRow,
};
use gridflow_api::reports::query::{Compare, PeriodKind, QueryError, ReportKind, ReportQuery};
use gridflow_api::routes::reports::views::{self, as_of_words, upper_first};
use gridflow_api::routes::reports::{
    ExpensesReport, FixedAssetsReport, IncomeStatementReport, InventoryReport, MoneyAccountsReport,
    OpenItemsReport, SalesReport, VatReport, kpi_cards, pdf_notes, statement_table,
};
use gridflow_api::routes::settings::SettingsDto;
use gridflow_client::{ApiClient, ClientError, Download, ReportFile, safe_file_name};
use gridflow_core::Currency;
use gridflow_store::BusinessSettings;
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
            Err(QueryError::Invalid {
                field: Some(field),
                code,
                ..
            }) if FORM_FIELDS.contains(&field) && FIELD_CODES.contains(&code) => {
                errors.add(field, code);
                Err(errors)
            }
            Err(error) => {
                errors.add("form", "validation_error");
                errors.add("form_detail", &ApiError::from(error).to_string());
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

/// The fields of the period form that show their own error.
const FORM_FIELDS: [&str; 6] = ["year", "month", "quarter", "from", "to", "as_of"];

/// The codes of `ReportQuery::resolve` that `Messages.field-error` words; any other refusal
/// shows as a form error with the API's message.
const FIELD_CODES: [&str; 5] = [
    "required",
    "out_of_range",
    "date_range",
    "period_too_long",
    "as_of_outside",
];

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

/// A report body the shared builders could not print (an unknown currency code).
fn body_error(error: ApiError) -> ClientError {
    ClientError::Decode(error.to_string())
}

fn currency_of(code: &str) -> Result<Currency, ClientError> {
    Currency::parse(code).map_err(|_| ClientError::Decode(format!("unknown currency {code:?}")))
}

/// A statement table as a table with a label column.
fn money_table(title: String, table: MoneyTable) -> DataTable {
    let columns = table
        .header
        .into_iter()
        .enumerate()
        .map(|(index, title)| TableColumn {
            title,
            width: 0,
            align: if index == 0 {
                Align::Left
            } else {
                Align::Right
            },
        })
        .collect();
    let rows = table
        .rows
        .into_iter()
        .map(|money| {
            let mut cells = vec![money.label];
            cells.extend(money.values);
            TableRow {
                kind: money.kind,
                cells,
            }
        })
        .collect();
    DataTable {
        title,
        columns,
        rows,
        compact: false,
    }
}

/// The view of a report whose body the PDF shares (`gridflow_api::routes::reports::views`),
/// under the period's name, as the PDF's header shows it.
fn view(report: Report, lang: Lang, period: String, kpis: Vec<KpiCard>) -> ReportView {
    ReportView {
        report,
        title: text(lang, report.title()).to_owned(),
        period,
        kpis,
        tables: Vec::new(),
        notes: Vec::new(),
        income: None,
    }
}

fn income_view(report: IncomeStatementReport) -> Result<ReportView, ClientError> {
    let base = currency_of(&report.currency)?;
    let notes: Vec<Note> = report
        .notes
        .iter()
        .filter_map(|key| Note::from_key(key))
        .collect();
    let mut shown = view(
        Report::IncomeStatement,
        report.lang,
        report.period.label.clone(),
        kpi_cards(&report, base),
    );
    shown.tables = vec![money_table(
        text(report.lang, Label::IncomeStatementTitle).to_owned(),
        statement_table(&report, base),
    )];
    shown.notes = pdf_notes(&report, &notes);
    shown.income = Some(report);
    Ok(shown)
}

fn expenses_view(report: &ExpensesReport) -> Result<ReportView, ClientError> {
    let body = views::expenses(report).map_err(body_error)?;
    let mut shown = view(
        Report::Expenses,
        report.lang,
        report.period.label.clone(),
        body.kpis,
    );
    shown.tables = vec![body.levels];
    shown.notes = body.notes;
    Ok(shown)
}

fn sales_view(report: &SalesReport) -> Result<ReportView, ClientError> {
    let body = views::sales(report).map_err(body_error)?;
    let mut shown = view(
        Report::Sales,
        report.lang,
        report.period.label.clone(),
        body.kpis,
    );
    shown.tables = vec![body.by_category, body.by_product];
    Ok(shown)
}

fn vat_view(report: &VatReport) -> Result<ReportView, ClientError> {
    let body = views::vat(report).map_err(body_error)?;
    let mut shown = view(
        Report::Vat,
        report.lang,
        report.period.label.clone(),
        body.kpis,
    );
    shown.tables = vec![body.months, body.pending];
    Ok(shown)
}

fn inventory_view(report: &InventoryReport) -> Result<ReportView, ClientError> {
    let body = views::inventory(report).map_err(body_error)?;
    let mut shown = view(
        Report::Inventory,
        report.lang,
        report.period.label.clone(),
        body.kpis,
    );
    shown.tables = vec![body.stock, body.shrinkage];
    shown.tables.extend(body.unclassified);
    Ok(shown)
}

/// Receivables and payables are headed by their date, as in the PDF.
fn open_items_view(report: &OpenItemsReport, kind: Report) -> Result<ReportView, ClientError> {
    let body = views::open_items(report).map_err(body_error)?;
    let period = upper_first(&as_of_words(report.lang, report.as_of));
    let mut shown = view(kind, report.lang, period, body.kpis);
    shown.tables = vec![body.buckets, body.contacts, body.items];
    Ok(shown)
}

fn money_view(report: &MoneyAccountsReport) -> Result<ReportView, ClientError> {
    let body = views::money_accounts(report).map_err(body_error)?;
    let mut shown = view(
        Report::MoneyAccounts,
        report.lang,
        report.period.label.clone(),
        Vec::new(),
    );
    shown.tables = vec![body.balances];
    shown.tables.extend(body.movements);
    shown.notes = body.notes;
    Ok(shown)
}

fn assets_view(report: &FixedAssetsReport) -> Result<ReportView, ClientError> {
    let body = views::fixed_assets(report).map_err(body_error)?;
    let mut shown = view(
        Report::FixedAssets,
        report.lang,
        report.period.label.clone(),
        body.kpis,
    );
    shown.tables = vec![body.assets];
    Ok(shown)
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
    /// A download (and its save dialog) is running. It outlives a sign-out, so that a second
    /// dialog never opens while the first one is up.
    downloading: bool,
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

/// The report and the period form as the screen holds them. The first language, "Business
/// setting", sends none: the API then uses the business's report language, as the PDFs do.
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
        1 => Some(Lang::Es),
        2 => Some(Lang::En),
        _ => None,
    };
    let form = PeriodForm {
        kind,
        year: screen.get_year().into(),
        month: (screen.get_month_index() + 1).to_string(),
        quarter: (screen.get_quarter_index() + 1).to_string(),
        from: screen.get_from().into(),
        to: screen.get_to().into(),
        compare,
        lang,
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
                downloading: data.downloading,
                ..ReportData::default()
            };
        }
        let screen = app.global::<Reports>();
        screen.set_report_index(0);
        screen.set_errors(ReportErrors::default());
        screen.set_loading(false);
        screen.set_saved_path("".into());
        self.clear_report(app);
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

    /// Whether a report is being downloaded and saved.
    pub(super) fn saving_report(&self) -> bool {
        self.lock().reports.downloading
    }

    /// Downloads `target` for the form's period and saves it where the user chooses. The save
    /// dialog runs off the UI thread; only one download runs at a time, also across a
    /// sign-out.
    ///
    /// The dialog has no parent window: Slint gives the window's handle only on the UI thread,
    /// while the dialog opens on a blocking thread once the file has arrived, and passing the
    /// raw handle across threads needs `unsafe`, which this crate does not allow.
    fn download_target(&self, target: Target) {
        if self.lock().reports.downloading {
            return;
        }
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
        self.lock().reports.downloading = true;
        let picker = self.session_picker(&client);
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
                this.lock().reports.downloading = false;
                this.with_window(|app| app.global::<Reports>().set_downloading(false));
                if !this.is_current(shell) {
                    return;
                }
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
