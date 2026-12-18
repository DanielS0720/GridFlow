//! Report PDFs (spec §8.3): Typst templates from `templates/`, compiled in the process with the
//! bundled Inter fonts and exported with `typst-pdf`.
//!
//! A template never sees a string built from user text. Every value reaches it through one
//! file, `data.json`, which the template reads with `json("data.json")`, so a business or
//! category name such as `#set page(width: 1pt)` or `$x$` is printed as it is and never run.
//! The compiler can read exactly three files besides the template: `data.json`, `sankey.svg`
//! and the logo (`logo.png`, `logo.jpg` or `logo.svg`). There are no packages, no disk and no
//! network, and the only fonts are [`FONTS`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use gridflow_store::Logo;
use serde::Serialize;
use serde_json::Value;
use typst::diag::{FileError, FileResult, SourceDiagnostic, Warned};
use typst::ecow::EcoVec;
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::{Frame, FrameItem, Point};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

use super::BrandColours;
use super::fonts::FONTS;
use super::i18n::{Label, Lang, text};
use crate::error::ApiError;

/// The layout every report shares: the page, the header, the footer, the KPI block and the
/// table helpers.
const BASE: &str = include_str!("../../../../templates/base.typ");
const INCOME_STATEMENT: &str = include_str!("../../../../templates/income_statement.typ");
const EXPENSES: &str = include_str!("../../../../templates/expenses.typ");
const SALES: &str = include_str!("../../../../templates/sales.typ");
const INVENTORY: &str = include_str!("../../../../templates/inventory.typ");
const VAT: &str = include_str!("../../../../templates/vat.typ");
/// Receivables and payables share one layout.
const OPEN_ITEMS: &str = include_str!("../../../../templates/open_items.typ");
const MONEY_ACCOUNTS: &str = include_str!("../../../../templates/money_accounts.typ");
const FIXED_ASSETS: &str = include_str!("../../../../templates/fixed_assets.typ");
const PACKAGE: &str = include_str!("../../../../templates/package.typ");

/// Every report's own layout, in the order of the package (spec §8.2). Each file only defines
/// the function that lays out its report's body.
const REPORT_LAYOUTS: [&str; 8] = [
    INCOME_STATEMENT,
    EXPENSES,
    SALES,
    INVENTORY,
    VAT,
    OPEN_ITEMS,
    MONEY_ACCOUNTS,
    FIXED_ASSETS,
];

/// The file the data of a report is read from.
pub const DATA_FILE: &str = "data.json";
/// The file the Sankey picture is read from.
pub const SANKEY_FILE: &str = "sankey.svg";
/// Where the template sits in the compiler's file system.
const MAIN_FILE: &str = "main.typ";
/// How many compilations a cached result of Typst's memoisation may go unused before it is
/// dropped, so that a long-running server does not keep every report it ever rendered.
const CACHE_MAX_AGE: usize = 10;

/// A report layout: one per report of spec §8.2, and the package of all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    IncomeStatement,
    Expenses,
    Sales,
    Inventory,
    Vat,
    Receivables,
    Payables,
    MoneyAccounts,
    FixedAssets,
    /// A cover, then every other report in the order above, each from a new page.
    Package,
}

impl Template {
    /// The Typst source: the shared layout, the layouts the report needs, then the document,
    /// which reads `data.json` and lays it out on the report's pages.
    fn source(self) -> String {
        let (layouts, body): (&[&str], &str) = match self {
            Template::IncomeStatement => (&[INCOME_STATEMENT], "income-statement-body"),
            Template::Expenses => (&[EXPENSES], "expenses-body"),
            Template::Sales => (&[SALES], "sales-body"),
            Template::Inventory => (&[INVENTORY], "inventory-body"),
            Template::Vat => (&[VAT], "vat-body"),
            Template::Receivables | Template::Payables => (&[OPEN_ITEMS], "open-items-body"),
            Template::MoneyAccounts => (&[MONEY_ACCOUNTS], "money-accounts-body"),
            Template::FixedAssets => (&[FIXED_ASSETS], "fixed-assets-body"),
            Template::Package => (&REPORT_LAYOUTS, "package-body"),
        };
        let page = match self {
            Template::Package => "report-pages",
            _ => "report",
        };
        let mut source = String::from(BASE);
        for layout in layouts {
            source.push('\n');
            source.push_str(layout);
        }
        if self == Template::Package {
            source.push('\n');
            source.push_str(PACKAGE);
        }
        source.push_str(&format!(
            "\n#let data = json(\"{DATA_FILE}\")\n#show: {page}.with(data)\n#{body}(data)\n"
        ));
        source
    }
}

/// The file the template reads a logo from, by its media type; `None` for a type a report
/// cannot show.
pub fn logo_file(logo: &Logo) -> Option<&'static str> {
    match logo.media_type.as_str() {
        "image/png" => Some("logo.png"),
        "image/jpeg" => Some("logo.jpg"),
        "image/svg+xml" => Some("logo.svg"),
        _ => None,
    }
}

/// The bundled fonts, parsed once.
static LOADED_FONTS: LazyLock<Vec<Font>> = LazyLock::new(|| {
    FONTS
        .iter()
        .flat_map(|font| Font::iter(Bytes::new(*font)))
        .collect()
});

/// What the compiler knows about [`LOADED_FONTS`]: those fonts and no others.
static BOOK: LazyLock<LazyHash<FontBook>> =
    LazyLock::new(|| LazyHash::new(FontBook::from_fonts(LOADED_FONTS.iter())));

/// Typst's standard library with its default features.
static LIBRARY: LazyLock<LazyHash<Library>> =
    LazyLock::new(|| LazyHash::new(<Library as LibraryExt>::default()));

/// The id of a file at the root of the compiler's file system.
fn file_id(name: &str) -> Result<FileId, ApiError> {
    let path = VirtualPath::new(format!("/{name}"))
        .map_err(|error| ApiError::Backend(format!("the report file {name}: {error:?}")))?;
    Ok(RootedPath::new(VirtualRoot::Project, path).intern())
}

/// Everything one report PDF is compiled from: the template, `data.json`, the Sankey and the
/// logo, and the date the report is generated on (Typst's `datetime.today()`).
pub struct ReportWorld {
    main: Source,
    files: HashMap<FileId, Bytes>,
    today: NaiveDate,
}

impl ReportWorld {
    /// A world for `template`. `data` must be a JSON object; it is served as `data.json` with
    /// two more fields that say which pictures there are: `sankey` (`"sankey.svg"` or `null`)
    /// and `logo` (`"logo.png"`, `"logo.jpg"`, `"logo.svg"` or `null`).
    pub fn new(
        template: Template,
        data: &Value,
        sankey_svg: Option<&str>,
        logo: Option<&Logo>,
        today: NaiveDate,
    ) -> Result<ReportWorld, ApiError> {
        let mut data = data.clone();
        let Some(fields) = data.as_object_mut() else {
            return Err(ApiError::Backend(
                "report data must be a JSON object".into(),
            ));
        };
        let mut files = HashMap::new();
        let mut sankey_name = Value::Null;
        if let Some(svg) = sankey_svg {
            files.insert(file_id(SANKEY_FILE)?, Bytes::from_string(svg.to_owned()));
            sankey_name = Value::from(SANKEY_FILE);
        }
        let mut logo_name = Value::Null;
        if let Some(logo) = logo {
            match logo_file(logo) {
                Some(name) => {
                    files.insert(file_id(name)?, Bytes::new(logo.bytes.clone()));
                    logo_name = Value::from(name);
                }
                None => tracing::warn!(
                    media_type = %logo.media_type,
                    "the stored logo has a type a report cannot show, leaving it out"
                ),
            }
        }
        fields.insert("sankey".into(), sankey_name);
        fields.insert("logo".into(), logo_name);
        let json = serde_json::to_vec(&data)
            .map_err(|error| ApiError::Backend(format!("report data: {error}")))?;
        files.insert(file_id(DATA_FILE)?, Bytes::new(json));
        Ok(ReportWorld {
            main: Source::new(file_id(MAIN_FILE)?, template.source()),
            files,
            today,
        })
    }
}

fn not_found(id: FileId) -> FileError {
    FileError::NotFound(PathBuf::from(id.vpath().get_with_slash()))
}

impl World for ReportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &BOOK
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(not_found(id))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main.id() {
            return Ok(Bytes::from_string(self.main.clone()));
        }
        self.files.get(&id).cloned().ok_or_else(|| not_found(id))
    }

    fn font(&self, index: usize) -> Option<Font> {
        LOADED_FONTS.get(index).cloned()
    }

    /// The report's generation date, whatever the offset: it already is the server's business
    /// date ([`crate::clock`]).
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        let month = u8::try_from(self.today.month()).ok()?;
        let day = u8::try_from(self.today.day()).ok()?;
        Datetime::from_ymd(self.today.year(), month, day)
    }
}

/// The messages of Typst diagnostics, one a line, with their hints.
fn describe(diagnostics: &EcoVec<SourceDiagnostic>) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| {
            let mut line = diagnostic.message.to_string();
            for hint in &diagnostic.hints {
                line.push_str(&format!(" (hint: {})", hint.v));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Compiles `world`; the error is the description of the diagnostics.
fn compile(world: &ReportWorld) -> Result<PagedDocument, String> {
    let Warned { output, warnings } = typst::compile::<PagedDocument>(world);
    if !warnings.is_empty() {
        tracing::debug!(warnings = %describe(&warnings), "the report compiled with warnings");
    }
    output.map_err(|errors| describe(&errors))
}

/// The PDF of a compiled report.
fn export(document: &PagedDocument) -> Result<Vec<u8>, String> {
    let options = PdfOptions {
        creator: Smart::Custom(Some("GridFlow".to_owned())),
        ..PdfOptions::default()
    };
    typst_pdf::pdf(document, &options).map_err(|errors| describe(&errors))
}

/// Compiles the report, then `finish` turns the document into the result. With a logo, a
/// failure is tried once more without it: a stored logo that cannot be drawn leaves the report
/// without a logo (logged at WARN) and never fails it. Any other failure is logged and is
/// `500 internal_error`, without detail for the client.
fn with_document<T>(
    template: Template,
    data: &Value,
    sankey_svg: Option<&str>,
    logo: Option<&Logo>,
    today: NaiveDate,
    finish: impl Fn(&PagedDocument) -> Result<T, String>,
) -> Result<T, ApiError> {
    let attempt = |logo: Option<&Logo>| -> Result<Result<T, String>, ApiError> {
        let world = ReportWorld::new(template, data, sankey_svg, logo, today)?;
        let result = compile(&world).and_then(|document| finish(&document));
        typst::comemo::evict(CACHE_MAX_AGE);
        Ok(result)
    };
    let detail = match attempt(logo)? {
        Ok(done) => return Ok(done),
        Err(detail) if logo.is_some() => {
            tracing::warn!(
                %detail,
                "the stored logo cannot be drawn, rendering the report without it"
            );
            match attempt(None)? {
                Ok(done) => return Ok(done),
                Err(detail) => detail,
            }
        }
        Err(detail) => detail,
    };
    tracing::error!(?template, %detail, "the report PDF cannot be rendered");
    Err(ApiError::Backend(format!(
        "the {template:?} PDF cannot be rendered"
    )))
}

/// Renders a report PDF: `typst::compile` of `template` over `data`, then `typst_pdf::pdf`.
///
/// `data` must be a JSON object with the fields the template reads (see [`ReportFrame`] and
/// the template). `sankey_svg` is the Sankey picture, if the report shows one; `logo` the
/// business logo, if there is one; `today` the generation date. A logo that cannot be drawn is
/// left out (WARN). A template that does not compile is logged and is `500 internal_error`.
pub fn render_pdf(
    template: Template,
    data: &Value,
    sankey_svg: Option<&str>,
    logo: Option<&Logo>,
    today: NaiveDate,
) -> Result<Vec<u8>, ApiError> {
    with_document(template, data, sankey_svg, logo, today, export)
}

/// What a compiled report holds, for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSummary {
    /// The runs of text of every page, in order, joined without separators. Text inside the
    /// pictures (the Sankey) is not included.
    pub text: String,
    /// The same, page by page.
    pub page_texts: Vec<String>,
    /// The size of each page in millimetres, rounded (A4 is 210 × 297).
    pub pages_mm: Vec<(i64, i64)>,
    /// How many pictures the pages show (the logo and the Sankey).
    pub images: usize,
    /// Runs of text drawn over one another: two runs on the same line of a page whose
    /// horizontal extents overlap, such as an amount too wide for its table column running
    /// into the next one. Each entry names both runs. Also every run that reaches past the
    /// left or right page margin (`base.typ` keeps 16 mm on each side), such as an amount too
    /// wide for the last KPI card. Empty when nothing collides.
    pub overlaps: Vec<String>,
}

/// A run of text where it is drawn on its page, in points.
struct PlacedRun {
    text: String,
    baseline: f64,
    left: f64,
    right: f64,
}

/// Collects the text, the pictures and the placed runs of `frame`, drawn at `origin`. Groups
/// are offset by their translation; reports never scale or rotate text.
fn walk(
    frame: &Frame,
    origin: Point,
    text: &mut String,
    images: &mut usize,
    runs: &mut Vec<PlacedRun>,
) {
    for (position, item) in frame.items() {
        let at = origin + *position;
        match item {
            FrameItem::Group(group) => {
                let shifted = at + Point::new(group.transform.tx, group.transform.ty);
                walk(&group.frame, shifted, text, images, runs);
            }
            FrameItem::Text(run) => {
                text.push_str(&run.text);
                runs.push(PlacedRun {
                    text: run.text.to_string(),
                    baseline: at.y.to_pt(),
                    left: at.x.to_pt(),
                    right: (at.x + run.width()).to_pt(),
                });
            }
            FrameItem::Image(..) => *images += 1,
            _ => {}
        }
    }
}

/// The pairs of runs of one page that share a baseline and overlap by more than a hair. Every
/// pair is compared: runs on lines a hair apart (side-by-side cards whose lines do not quite
/// align) would otherwise interleave when sorted.
fn overlapping(mut runs: Vec<PlacedRun>) -> Vec<String> {
    const TOLERANCE: f64 = 0.25;
    runs.sort_by(|a, b| {
        a.baseline
            .total_cmp(&b.baseline)
            .then(a.left.total_cmp(&b.left))
    });
    let mut found = Vec::new();
    for (index, first) in runs.iter().enumerate() {
        for second in &runs[index + 1..] {
            if second.baseline - first.baseline >= TOLERANCE {
                break;
            }
            if first.left < second.right - TOLERANCE && second.left < first.right - TOLERANCE {
                let (left, right) = if first.left <= second.left {
                    (first, second)
                } else {
                    (second, first)
                };
                found.push(format!("{:?} runs into {:?}", left.text, right.text));
            }
        }
    }
    found
}

/// The left and right page margin of `base.typ`, in points (16 mm).
const MARGIN_X_PT: f64 = 16.0 * 72.0 / 25.4;

/// The runs of one page `width` points wide that reach past its left or right margin.
fn past_margins(runs: &[PlacedRun], width: f64) -> Vec<String> {
    const TOLERANCE: f64 = 0.25;
    runs.iter()
        .filter(|run| {
            run.left < MARGIN_X_PT - TOLERANCE || run.right > width - MARGIN_X_PT + TOLERANCE
        })
        .map(|run| format!("{:?} runs past the page margin", run.text))
        .collect()
}

fn summarise(document: &PagedDocument) -> DocumentSummary {
    let mut summary = DocumentSummary {
        text: String::new(),
        page_texts: Vec::new(),
        pages_mm: Vec::new(),
        images: 0,
        overlaps: Vec::new(),
    };
    for page in document.pages() {
        let size = page.frame.size();
        summary
            .pages_mm
            .push((size.x.to_mm().round() as i64, size.y.to_mm().round() as i64));
        let mut text = String::new();
        let mut runs = Vec::new();
        walk(
            &page.frame,
            Point::zero(),
            &mut text,
            &mut summary.images,
            &mut runs,
        );
        summary.overlaps.extend(past_margins(&runs, size.x.to_pt()));

        summary.overlaps.extend(overlapping(runs));
        summary.text.push_str(&text);
        summary.page_texts.push(text);
    }
    summary
}

/// What a report PDF would hold (see [`DocumentSummary`]), compiled exactly as
/// [`render_pdf`] compiles it, a logo that cannot be drawn included. For tests.
pub fn inspect_document(
    template: Template,
    data: &Value,
    sankey_svg: Option<&str>,
    logo: Option<&Logo>,
    today: NaiveDate,
) -> Result<DocumentSummary, ApiError> {
    with_document(template, data, sankey_svg, logo, today, |document| {
        Ok(summarise(document))
    })
}

/// The text a report PDF would hold: [`DocumentSummary::text`]. For tests.
pub fn document_text(
    template: Template,
    data: &Value,
    sankey_svg: Option<&str>,
    logo: Option<&Logo>,
    today: NaiveDate,
) -> Result<String, ApiError> {
    inspect_document(template, data, sankey_svg, logo, today).map(|summary| summary.text)
}

/// A report ready to be rendered: what [`render_pdf`] takes, and the name of the file.
pub struct PdfDocument {
    pub template: Template,
    pub data: Value,
    pub sankey_svg: Option<String>,
    pub logo: Option<Logo>,
    /// The generation date.
    pub today: NaiveDate,
    /// The ASCII file name the download is offered as, such as
    /// `estado-de-resultados-2027-03.pdf`.
    pub filename: String,
}

impl PdfDocument {
    /// The PDF. Slow: call it off the async runtime.
    pub fn render(&self) -> Result<Vec<u8>, ApiError> {
        render_pdf(
            self.template,
            &self.data,
            self.sankey_svg.as_deref(),
            self.logo.as_ref(),
            self.today,
        )
    }

    /// What the PDF would hold; see [`inspect_document`].
    pub fn inspect(&self) -> Result<DocumentSummary, ApiError> {
        inspect_document(
            self.template,
            &self.data,
            self.sankey_svg.as_deref(),
            self.logo.as_ref(),
            self.today,
        )
    }
}

/// The business colours as the templates read them.
#[derive(Debug, Clone, Serialize)]
pub struct BrandData {
    pub primary: String,
    pub secondary: String,
    pub accent: String,
}

impl From<&BrandColours> for BrandData {
    fn from(brand: &BrandColours) -> Self {
        BrandData {
            primary: brand.primary.clone(),
            secondary: brand.secondary.clone(),
            accent: brand.accent.clone(),
        }
    }
}

/// Who the report is of, as printed in its header.
#[derive(Debug, Clone, Serialize)]
pub struct BusinessData {
    pub name: String,
    pub legal_name: Option<String>,
    pub tax_id: Option<String>,
}

/// The fixed texts of the page itself, in the report's language.
#[derive(Debug, Clone, Serialize)]
pub struct PageLabels {
    /// "Generado por GridFlow"; the footer reads "Generado por GridFlow · página X de Y".
    pub generated_by: &'static str,
    pub page: &'static str,
    pub of: &'static str,
    pub generated_on: &'static str,
    pub tax_id: &'static str,
    pub notes: &'static str,
}

impl PageLabels {
    pub fn new(lang: Lang) -> PageLabels {
        PageLabels {
            generated_by: text(lang, Label::PdfGeneratedBy),
            page: text(lang, Label::PdfPage),
            of: text(lang, Label::PdfPageOf),
            generated_on: text(lang, Label::PdfGeneratedOn),
            tax_id: text(lang, Label::PdfTaxId),
            notes: text(lang, Label::PdfNotes),
        }
    }
}

/// What `report(data, body)` of `base.typ` reads: every report's data has these fields at its
/// top level (flatten it into the report's own data).
#[derive(Debug, Clone, Serialize)]
pub struct ReportFrame {
    /// `es` or `en`: the language of the fixed texts, and of hyphenation.
    pub lang: &'static str,
    pub title: String,
    /// The short name of the period, such as `marzo de 2027`.
    pub period: String,
    /// The dates in words.
    pub range: String,
    /// The generation date in words.
    pub generated: String,
    pub business: BusinessData,
    pub brand: BrandData,
    pub labels: PageLabels,
}

/// How a KPI compares with another period, as `kpi-card` of `base.typ` prints it.
#[derive(Debug, Clone, Serialize)]
pub struct KpiChange {
    /// `▲`, `▼`, `–` (a change that prints as 0.0 %) or `""` (no comparable amount: the other
    /// amount is 0).
    pub arrow: &'static str,
    /// The change as a signed percentage, such as `+12.5%`, or `—` when the other amount is 0.
    pub change: String,
    /// `good` (green), `bad` (red) or `flat` (grey: no change, or a figure that is neither
    /// better nor worse when higher).
    pub tone: &'static str,
    /// What it is compared with, such as `vs. periodo anterior`.
    pub against: String,
}

/// A KPI card of `base.typ`: label, amount, margin and changes, all ready to print.
#[derive(Debug, Clone, Serialize)]
pub struct KpiCard {
    pub label: String,
    pub amount: String,
    /// The amount is below zero (printed red).
    pub negative: bool,
    /// Such as `Margen 25.0%`.
    pub margin: Option<String>,
    pub changes: Vec<KpiChange>,
}

/// The kind of a row of `money-table`, which decides its style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    /// A section's name and total, bold.
    Section,
    /// A line of a section, indented.
    Line,
    /// A profit between sections, bold on a band.
    Subtotal,
    /// The bottom line, bold between brand rules.
    Total,
    /// An estimate (the ISR estimate), italic.
    Estimate,
    /// A figure shown for information only, italic and grey.
    Informative,
    /// A row of a plain list, such as a product of the sales report: regular, not indented.
    Item,
}

/// A row of `money-table`: the label and one printed value per amount column.
#[derive(Debug, Clone, Serialize)]
pub struct MoneyRow {
    pub kind: RowKind,
    pub label: String,
    pub values: Vec<String>,
}

/// A `money-table` of `base.typ`: the column titles (the first is the label column), the
/// rows, and the width of each amount column in millimetres.
#[derive(Debug, Clone, Serialize)]
pub struct MoneyTable {
    pub header: Vec<String>,
    pub rows: Vec<MoneyRow>,
    pub widths: Vec<u32>,
}

/// How the cells of a [`DataTable`] column are aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Right,
}

/// A column of a [`DataTable`].
#[derive(Debug, Clone, Serialize)]
pub struct TableColumn {
    pub title: String,
    /// The width in millimetres; 0 takes what the other columns leave.
    pub width: u32,
    pub align: Align,
}

/// A row of a [`DataTable`]: its style and one printed cell per column.
#[derive(Debug, Clone, Serialize)]
pub struct TableRow {
    pub kind: RowKind,
    pub cells: Vec<String>,
}

/// A titled table of `data-table` in `base.typ`, with any columns. Its header row repeats on
/// every page the table runs over.
#[derive(Debug, Clone, Serialize)]
pub struct DataTable {
    pub title: String,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<TableRow>,
    /// Smaller text (7 pt) and padding, for tables with many amount columns, so an amount of up
    /// to eight digits (`$99,999,999.99`) fits a 20 mm column.
    pub compact: bool,
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;

    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
    }

    fn world(sankey: Option<&str>, logo: Option<&Logo>) -> ReportWorld {
        ReportWorld::new(
            Template::IncomeStatement,
            &json!({ "a": 1 }),
            sankey,
            logo,
            today(),
        )
        .unwrap()
    }

    fn logo(media_type: &str, bytes: &[u8]) -> Logo {
        Logo {
            media_type: media_type.to_owned(),
            bytes: bytes.to_vec(),
            sha256: [0; 32],
            updated_at: Utc::now(),
        }
    }

    const SQUARE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>";

    #[test]
    fn world_refuses_other_files() {
        let png = logo("image/png", b"not really a png");
        let world = world(Some(SQUARE), Some(&png));
        let data: Value =
            serde_json::from_slice(&world.file(file_id(DATA_FILE).unwrap()).unwrap()).unwrap();
        assert_eq!(
            data,
            json!({ "a": 1, "sankey": "sankey.svg", "logo": "logo.png" })
        );
        assert!(world.file(file_id(SANKEY_FILE).unwrap()).is_ok());
        assert_eq!(
            world.file(file_id("logo.png").unwrap()).unwrap().as_slice(),
            b"not really a png"
        );
        assert!(world.source(world.main()).is_ok());
        for name in [
            "logo.svg",
            "logo.jpg",
            "base.typ",
            "other.json",
            "../data.json",
            "etc/passwd",
            "C:/Windows/win.ini",
        ] {
            let Ok(id) = file_id(name) else { continue };
            assert!(
                matches!(world.file(id), Err(FileError::NotFound(_))),
                "{name}"
            );
            assert!(world.source(id).is_err(), "{name}");
        }
        assert!(matches!(
            world.source(file_id(DATA_FILE).unwrap()),
            Err(FileError::NotFound(_))
        ));
        let bare = self::world(None, None);
        assert!(bare.file(file_id(SANKEY_FILE).unwrap()).is_err());
        assert!(bare.file(file_id("logo.png").unwrap()).is_err());
        let data: Value =
            serde_json::from_slice(&bare.file(file_id(DATA_FILE).unwrap()).unwrap()).unwrap();
        assert_eq!(data["sankey"], Value::Null);
        assert_eq!(data["logo"], Value::Null);
    }

    #[test]
    fn world_has_only_the_bundled_fonts_and_the_report_date() {
        let world = world(None, None);
        assert_eq!(LOADED_FONTS.len(), 4);
        assert!(world.font(4).is_none());
        let families: Vec<_> = world.book().families().map(|(name, _)| name).collect();
        assert_eq!(families, vec!["Inter"]);
        assert_eq!(world.today(None), Datetime::from_ymd(2027, 4, 15));
    }

    #[test]
    fn logo_files_by_type() {
        assert_eq!(logo_file(&logo("image/png", b"")), Some("logo.png"));
        assert_eq!(logo_file(&logo("image/jpeg", b"")), Some("logo.jpg"));
        assert_eq!(logo_file(&logo("image/svg+xml", b"")), Some("logo.svg"));
        assert_eq!(logo_file(&logo("image/gif", b"")), None);
        let gif = logo("image/gif", b"GIF89a");
        let data = world(None, Some(&gif)).files.len();
        assert_eq!(data, 1);
    }

    #[test]
    fn data_must_be_an_object() {
        let result = ReportWorld::new(
            Template::IncomeStatement,
            &json!([1, 2]),
            None,
            None,
            today(),
        );
        assert!(matches!(result, Err(ApiError::Backend(_))));
    }

    #[test]
    fn a_template_that_cannot_compile_is_an_internal_error() {
        let result = render_pdf(
            Template::IncomeStatement,
            &json!({ "lang": "es" }),
            None,
            None,
            today(),
        );
        assert!(matches!(result, Err(ApiError::Backend(_))));
    }
}
