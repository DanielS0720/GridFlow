//! The data of each report PDF (spec §8.3), built from the same report its JSON endpoint answers
//! with, and of the package of every report. Amounts, percentages and dates are printed here, in
//! the report's language; the templates of `templates/` only lay them out.

use chrono::NaiveDate;
use gridflow_core::sankey::SankeyNodeId;
use gridflow_core::{AssetCategory, Currency};
use gridflow_store::{BusinessProfile, OpenItemKind, OperationKind};
use serde::Serialize;
use serde_json::Value;

use super::{
    Better, Built, ChangeDto, ExpensesReport, FixedAssetRowDto, FixedAssetsReport, IncomeBuilt,
    IncomeHeadings, IncomeStatementPdfData, InventoryReport, MoneyAccountsReport, OpenItemsReport,
    PDF_SANKEY, PackageBuilt, PeriodDto, Prepared, SalesReport, SalesRowDto, SalesTotalsDto,
    VatReport, change, change_cell, draw_sankey, drawable_sankey, kpi_cards, kpi_changes,
    pdf_notes, statement_table,
};
use crate::error::ApiError;
use crate::reports::build::assets::AssetState;
use crate::reports::format;
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::pdf::{
    Align, BusinessData, DataTable, KpiCard, PageLabels, ReportFrame, RowKind, TableColumn,
    TableRow,
};
use crate::reports::svg::{SankeyStyle, Unavailable};
use crate::reports::{BrandColours, Note, node_label};

/// The headings of the KPI block.
#[derive(Debug, Serialize)]
pub(super) struct KpiHeadings {
    kpis: &'static str,
}

/// What `templates/expenses.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct ExpensesPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    levels: DataTable,
    notes: Vec<String>,
}

/// What `templates/sales.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct SalesPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    by_category: DataTable,
    by_product: DataTable,
}

/// What `templates/inventory.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct InventoryPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    stock: DataTable,
    shrinkage: DataTable,
    /// Only when there are such adjustments.
    unclassified: Option<DataTable>,
}

/// What `templates/vat.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct VatPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    months: DataTable,
    pending: DataTable,
}

/// What `templates/open_items.typ` reads, for receivables and for payables.
#[derive(Debug, Serialize)]
pub(super) struct OpenItemsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    buckets: DataTable,
    contacts: DataTable,
    items: DataTable,
}

/// What `templates/money_accounts.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct MoneyAccountsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    balances: DataTable,
    /// One table per account with movements in the period.
    movements: Vec<DataTable>,
    notes: Vec<String>,
}

/// What `templates/fixed_assets.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct FixedAssetsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    kpis: Vec<KpiCard>,
    assets: DataTable,
}

/// The data of every report of the package, each as its own PDF reads it.
#[derive(Debug, Serialize)]
pub(super) struct PackageSections {
    income_statement: IncomeStatementPdfData,
    expenses: ExpensesPdfData,
    sales: SalesPdfData,
    inventory: InventoryPdfData,
    vat: VatPdfData,
    receivables: OpenItemsPdfData,
    payables: OpenItemsPdfData,
    money_accounts: MoneyAccountsPdfData,
    fixed_assets: FixedAssetsPdfData,
}

/// What `templates/package.typ` reads: the cover's frame and every report.
#[derive(Debug, Serialize)]
pub(super) struct PackagePdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    sections: PackageSections,
}

fn column(title: impl Into<String>, width: u32, align: Align) -> TableColumn {
    TableColumn {
        title: title.into(),
        width,
        align,
    }
}

fn row(kind: RowKind, cells: Vec<String>) -> TableRow {
    TableRow { kind, cells }
}

/// `label` with its first letter in upper case: "Al 31 de marzo de 2027".
fn upper_first(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A date in a table: `2027-03-31`, the same in both languages.
fn short_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// The sum of `amounts`; an overflow means the books are inconsistent.
fn sum(mut amounts: impl Iterator<Item = i64>) -> Result<i64, ApiError> {
    amounts.try_fold(0i64, |total, amount| {
        total
            .checked_add(amount)
            .ok_or_else(|| ApiError::Backend("a report total overflows".into()))
    })
}

fn currency(code: &str) -> Result<Currency, ApiError> {
    Currency::parse(code).map_err(|error| ApiError::Backend(format!("currency {code}: {error}")))
}

/// The printed name of an asset category.
pub fn asset_category_label(category: AssetCategory) -> Label {
    match category {
        AssetCategory::Computer => Label::AssetComputer,
        AssetCategory::Furniture => Label::AssetFurniture,
        AssetCategory::Machinery => Label::AssetMachinery,
        AssetCategory::Vehicle => Label::AssetVehicle,
        AssetCategory::Other => Label::AssetOther,
    }
}

/// The printed name of an operation kind.
pub fn operation_kind_label(kind: OperationKind) -> Label {
    match kind {
        OperationKind::Opening => Label::OpOpening,
        OperationKind::Purchase => Label::OpPurchase,
        OperationKind::Sale => Label::OpSale,
        OperationKind::Expense => Label::OpExpense,
        OperationKind::Collection => Label::OpCollection,
        OperationKind::Payment => Label::OpPayment,
        OperationKind::Transfer => Label::OpTransfer,
        OperationKind::OwnerContribution => Label::OpOwnerContribution,
        OperationKind::OwnerWithdrawal => Label::OpOwnerWithdrawal,
        OperationKind::InventoryAdjustment => Label::OpInventoryAdjustment,
        OperationKind::CustomerReturn => Label::OpCustomerReturn,
        OperationKind::SupplierReturn => Label::OpSupplierReturn,
        OperationKind::SaleDiscount => Label::OpSaleDiscount,
        OperationKind::PurchaseDiscount => Label::OpPurchaseDiscount,
        OperationKind::AssetPurchase => Label::OpAssetPurchase,
        OperationKind::AssetDisposal => Label::OpAssetDisposal,
        OperationKind::Depreciation => Label::Depreciation,
        OperationKind::Cancellation => Label::OpCancellation,
    }
}

/// The page every report PDF of one request shares: the period, the business, the language and
/// the generation date.
pub(super) struct PdfPage<'a> {
    prepared: &'a Prepared,
    profile: &'a BusinessProfile,
    brand: BrandColours,
    today: NaiveDate,
}

impl<'a> PdfPage<'a> {
    pub(super) fn new(
        prepared: &'a Prepared,
        profile: &'a BusinessProfile,
        today: NaiveDate,
    ) -> PdfPage<'a> {
        PdfPage {
            prepared,
            profile,
            brand: BrandColours::from_profile(profile),
            today,
        }
    }

    fn lang(&self) -> Lang {
        self.prepared.resolved.lang
    }

    fn base(&self) -> Currency {
        self.prepared.settings.base_currency
    }

    fn text(&self, label: Label) -> String {
        text(self.lang(), label).to_owned()
    }

    /// An amount in the base currency.
    fn money(&self, amount: i64) -> String {
        format::money(amount, self.base(), self.lang())
    }

    fn money_in(&self, amount: i64, currency: Currency) -> String {
        format::money(amount, currency, self.lang())
    }

    fn share(bp: Option<i64>) -> String {
        bp.map_or_else(|| "—".to_owned(), format::percent_bp)
    }

    /// "al 31 de marzo de 2027" / "as of March 31, 2027".
    fn as_of_words(&self) -> String {
        format!(
            "{} {}",
            text(self.lang(), Label::PdfAsOf),
            format::date(self.prepared.resolved.as_of, self.lang())
        )
    }

    fn frame(&self, title: Label, period: String, range: String) -> ReportFrame {
        let lang = self.lang();
        ReportFrame {
            lang: lang.key(),
            title: self.text(title),
            period,
            range,
            generated: format::date(self.today, lang),
            business: BusinessData {
                name: self.prepared.settings.business_name.clone(),
                legal_name: self.profile.legal_name.clone(),
                tax_id: self.profile.tax_id.clone(),
            },
            brand: (&self.brand).into(),
            labels: PageLabels::new(lang),
        }
    }

    /// The header of a report over the period: its name and its dates.
    fn period_frame(&self, title: Label) -> ReportFrame {
        self.frame(
            title,
            self.prepared.current_period().label,
            format::range(self.prepared.resolved.range, self.lang()),
        )
    }

    /// The header of a report at a date: "Al 31 de marzo de 2027".
    fn as_of_frame(&self, title: Label) -> ReportFrame {
        self.frame(title, upper_first(&self.as_of_words()), String::new())
    }

    fn headings(&self) -> KpiHeadings {
        KpiHeadings {
            kpis: text(self.lang(), Label::PdfKeyFigures),
        }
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

    /// A row that says the table is empty.
    fn no_data(&self, columns: usize) -> TableRow {
        let mut cells = vec![String::new(); columns];
        if let Some(first) = cells.first_mut() {
            *first = self.text(Label::NoData);
        }
        row(RowKind::Informative, cells)
    }

    /// The PDF data of `built`, as a JSON object, and the Sankey it shows, if any.
    pub(super) fn data(&self, built: &Built) -> Result<(Value, Option<String>), ApiError> {
        let (data, sankey) = match built {
            Built::Income(income) => {
                let (data, sankey) = self.income(income)?;
                (serde_json::to_value(data), sankey)
            }
            Built::Expenses(report, notes) => {
                (serde_json::to_value(self.expenses(report, notes)), None)
            }
            Built::Sales(report) => (serde_json::to_value(self.sales(report)), None),
            Built::Inventory(report) => (serde_json::to_value(self.inventory(report)), None),
            Built::Vat(report) => (serde_json::to_value(self.vat(report)), None),
            Built::OpenItems(report, kind) => {
                (serde_json::to_value(self.open_items(report, *kind)?), None)
            }
            Built::Money(report) => (serde_json::to_value(self.money_accounts(report)?), None),
            Built::Assets(report) => (serde_json::to_value(self.fixed_assets(report)?), None),
            Built::Package(package) => {
                let (data, sankey) = self.package(package)?;
                (serde_json::to_value(data), sankey)
            }
        };
        let data = data.map_err(|error| ApiError::Backend(format!("report PDF data: {error}")))?;
        Ok((data, sankey))
    }

    /// The income statement: KPIs, the Sankey (or why there is none), the statement and its
    /// notes.
    fn income(
        &self,
        built: &IncomeBuilt,
    ) -> Result<(IncomeStatementPdfData, Option<String>), ApiError> {
        let lang = self.lang();
        let prepared = self.prepared;
        let report = &built.report;
        let style = SankeyStyle {
            brand: self.brand.clone(),
            lang,
            currency: self.base(),
        };
        let options = PDF_SANKEY.layout();
        let (sankey_svg, sankey_note) = match drawable_sankey(&built.current, &options) {
            Ok(model) => {
                let names = |id: &SankeyNodeId| node_label(&model, *id, &prepared.names, lang);
                (Some(draw_sankey(&model, &names, &style, &options)?), None)
            }
            Err(Unavailable::NegativeTotal) => (None, Some(Label::NoteSankeyUnavailable)),
            // Safety net: unreachable after the D7 "Otros" grouping caps every section.
            Err(Unavailable::TooManyCategories) => (None, Some(Label::NoteSankeyTooManyCategories)),
        };
        let title = text(lang, Label::IncomeStatementTitle);
        let data = IncomeStatementPdfData {
            frame: self.period_frame(Label::IncomeStatementTitle),
            headings: IncomeHeadings {
                kpis: text(lang, Label::PdfKeyFigures),
                flow: text(lang, Label::PdfFlow),
                statement: title,
            },
            kpis: kpi_cards(report, self.base()),
            sankey_note: sankey_note.map(|label| text(lang, label)),
            table: statement_table(report, self.base()),
            notes: pdf_notes(report, &built.notes),
        };
        Ok((data, sankey_svg))
    }

    /// The comparison periods that were asked for, previous first.
    fn comparison_periods<'p>(
        previous: &'p Option<PeriodDto>,
        last_year: &'p Option<PeriodDto>,
    ) -> Vec<&'p PeriodDto> {
        [previous, last_year].into_iter().flatten().collect()
    }

    /// The expense breakdown: the total with its changes, then each level and its lines with
    /// their share and the amounts of the comparison periods.
    fn expenses(&self, report: &ExpensesReport, notes: &[Note]) -> ExpensesPdfData {
        let lang = self.lang();
        let mut columns = vec![
            column(self.text(Label::ColumnItem), 0, Align::Left),
            column(self.text(Label::ColumnAmount), 26, Align::Right),
            column(self.text(Label::ColumnShareOfTotal), 18, Align::Right),
        ];
        for period in Self::comparison_periods(&report.previous_period, &report.last_year_period) {
            columns.push(column(period.label.clone(), 26, Align::Right));
        }
        let cells = |label: &str, amount: i64, share: String, others: [&Option<ChangeDto>; 2]| {
            let mut cells = vec![label.to_owned(), self.money(amount), share];
            cells.extend(others.into_iter().flatten().map(|c| self.money(c.amount)));
            cells
        };
        let mut rows = Vec::new();
        for level in &report.levels {
            rows.push(row(
                RowKind::Section,
                cells(
                    &level.label,
                    level.total,
                    Self::share(level.share_bp),
                    [&level.previous, &level.last_year],
                ),
            ));
            for line in &level.lines {
                rows.push(row(
                    RowKind::Line,
                    cells(
                        &line.label,
                        line.amount,
                        Self::share(line.share_bp),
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
        let total_label = self.text(Label::TotalExpenses);
        rows.push(row(
            RowKind::Total,
            cells(
                &total_label,
                report.total,
                whole,
                [&report.previous, &report.last_year],
            ),
        ));
        let mut card = self.card(total_label, report.total);
        card.changes = kpi_changes(
            lang,
            report.previous.as_ref(),
            report.last_year.as_ref(),
            Better::Lower,
        );
        ExpensesPdfData {
            frame: self.period_frame(Label::ExpensesTitle),
            headings: self.headings(),
            kpis: vec![card],
            levels: DataTable {
                title: self.text(Label::PdfByLevel),
                columns,
                rows,
                compact: false,
            },
            notes: notes
                .iter()
                .map(|note| text(lang, note.label()).to_owned())
                .collect(),
        }
    }

    /// One sales table: a row per category or product, then the totals.
    fn sales_table(
        &self,
        title: Label,
        name: Label,
        rows: &[SalesRowDto],
        totals: &SalesTotalsDto,
        periods: &[&PeriodDto],
    ) -> DataTable {
        let mut columns = vec![
            column(self.text(name), 0, Align::Left),
            column(self.text(Label::ColumnQuantity), 16, Align::Right),
            column(self.text(Label::Revenue), 25, Align::Right),
            column(self.text(Label::ColumnCost), 25, Align::Right),
            column(self.text(Label::GrossProfit), 25, Align::Right),
            column(self.text(Label::ColumnMargin), 14, Align::Right),
        ];
        for period in periods {
            columns.push(column(format!("vs. {}", period.label), 18, Align::Right));
        }
        let changes = |previous: &Option<ChangeDto>, last_year: &Option<ChangeDto>| {
            [previous, last_year]
                .into_iter()
                .flatten()
                .map(change_cell)
                .collect::<Vec<_>>()
        };
        let mut table_rows = Vec::new();
        for sales in rows {
            let mut cells = vec![
                sales.name.clone(),
                sales.quantity.to_string(),
                self.money(sales.revenue),
                self.money(sales.cost),
                self.money(sales.gross_profit),
                Self::share(sales.margin_bp),
            ];
            cells.extend(changes(&sales.previous, &sales.last_year));
            table_rows.push(row(RowKind::Item, cells));
        }
        if table_rows.is_empty() {
            table_rows.push(self.no_data(columns.len()));
        }
        let mut cells = vec![
            self.text(Label::Totals),
            String::new(),
            self.money(totals.revenue),
            self.money(totals.cost),
            self.money(totals.gross_profit),
            Self::share(totals.margin_bp),
        ];
        cells.extend(changes(&totals.previous, &totals.last_year));
        table_rows.push(row(RowKind::Total, cells));
        DataTable {
            title: self.text(title),
            columns,
            rows: table_rows,
            compact: false,
        }
    }

    /// Sales: revenue, cost and gross profit, then the sales by category and by product.
    fn sales(&self, report: &SalesReport) -> SalesPdfData {
        let lang = self.lang();
        let totals = &report.totals;
        let mut revenue = self.card(self.text(Label::Revenue), totals.revenue);
        revenue.changes = kpi_changes(
            lang,
            totals.previous.as_ref(),
            totals.last_year.as_ref(),
            Better::Higher,
        );
        let cost = self.card(self.text(Label::CostOfSales), totals.cost);
        let mut gross = self.card(self.text(Label::GrossProfit), totals.gross_profit);
        gross.margin = totals.margin_bp.map(|bp| {
            format!(
                "{} {}",
                text(lang, Label::ColumnMargin),
                format::percent_bp(bp)
            )
        });
        let periods = Self::comparison_periods(&report.previous_period, &report.last_year_period);
        SalesPdfData {
            frame: self.period_frame(Label::SalesTitle),
            headings: self.headings(),
            kpis: vec![revenue, cost, gross],
            by_category: self.sales_table(
                Label::PdfByCategory,
                Label::ColumnCategory,
                &report.by_category,
                totals,
                &periods,
            ),
            by_product: self.sales_table(
                Label::PdfByProduct,
                Label::ColumnProduct,
                &report.by_product,
                totals,
                &periods,
            ),
        }
    }

    /// The inventory: its value and the shrinkage, the stock at the date, the shrinkage of the
    /// period and the unclassified adjustments.
    fn inventory(&self, report: &InventoryReport) -> InventoryPdfData {
        let lang = self.lang();
        let mut value = self.card(self.text(Label::InventoryValue), report.total_value);
        if let Some(previous) = report.previous_total_value {
            value.changes = kpi_changes(
                lang,
                Some(&change(report.total_value, previous)),
                None,
                Better::Neither,
            );
        }
        let shrinkage = &report.shrinkage;
        let lost = self.card(shrinkage.label.clone(), shrinkage.total);

        let columns = vec![
            column(self.text(Label::ColumnProduct), 0, Align::Left),
            column(self.text(Label::ColumnSku), 26, Align::Left),
            column(self.text(Label::ColumnOnHand), 20, Align::Right),
            column(self.text(Label::ColumnUnitCost), 24, Align::Right),
            column(self.text(Label::ColumnValue), 28, Align::Right),
        ];
        let mut rows: Vec<TableRow> = report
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
                            .map_or_else(|| "—".to_owned(), |cost| self.money(cost)),
                        self.money(stock.value),
                    ],
                )
            })
            .collect();
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        rows.push(row(
            RowKind::Total,
            vec![
                self.text(Label::Totals),
                String::new(),
                String::new(),
                String::new(),
                self.money(report.total_value),
            ],
        ));
        let stock = DataTable {
            title: format!("{} {}", text(lang, Label::PdfStock), self.as_of_words()),
            columns,
            rows,
            compact: false,
        };

        let columns = vec![
            column(self.text(Label::ColumnProduct), 0, Align::Left),
            column(self.text(Label::ColumnQuantity), 20, Align::Right),
            column(self.text(Label::ColumnAmount), 28, Align::Right),
        ];
        let mut rows: Vec<TableRow> = shrinkage
            .rows
            .iter()
            .map(|lost| {
                row(
                    RowKind::Item,
                    vec![
                        lost.name.clone(),
                        lost.quantity.to_string(),
                        self.money(lost.amount),
                    ],
                )
            })
            .collect();
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        rows.push(row(
            RowKind::Total,
            vec![
                self.text(Label::Totals),
                String::new(),
                self.money(shrinkage.total),
            ],
        ));
        let shrinkage_table = DataTable {
            title: format!(
                "{} · {}",
                shrinkage.label,
                self.prepared.current_period().label
            ),
            columns,
            rows,
            compact: false,
        };

        let unclassified = (!shrinkage.unclassified.is_empty()).then(|| DataTable {
            title: shrinkage.unclassified_label.clone(),
            columns: vec![
                column(self.text(Label::ColumnDate), 22, Align::Left),
                column(self.text(Label::ColumnProduct), 0, Align::Left),
                column(self.text(Label::ColumnQuantity), 18, Align::Right),
                column(self.text(Label::ColumnCostOut), 26, Align::Right),
                column(self.text(Label::ColumnValueIn), 26, Align::Right),
            ],
            rows: shrinkage
                .unclassified
                .iter()
                .map(|line| {
                    row(
                        RowKind::Item,
                        vec![
                            short_date(line.date),
                            line.name.clone(),
                            line.quantity.to_string(),
                            self.money(line.cost_out),
                            self.money(line.value_in),
                        ],
                    )
                })
                .collect(),
            compact: false,
        });
        InventoryPdfData {
            frame: self.period_frame(Label::InventoryTitle),
            headings: self.headings(),
            kpis: vec![value, lost],
            stock,
            shrinkage: shrinkage_table,
            unclassified,
        }
    }

    /// VAT: collected, paid and the balance, month by month, and what is still pending.
    fn vat(&self, report: &VatReport) -> VatPdfData {
        let lang = self.lang();
        let collected = self.card(
            self.text(Label::VatOutputCollected),
            report.output_collected,
        );
        let paid = self.card(self.text(Label::VatInputPaid), report.input_paid);
        let mut net = self.card(report.net_label.clone(), report.net);
        net.amount = self.money(report.net.abs());
        net.negative = false;
        net.changes = kpi_changes(
            lang,
            report.previous.as_ref(),
            report.last_year.as_ref(),
            Better::Neither,
        );

        let columns = vec![
            column(self.text(Label::ColumnMonth), 0, Align::Left),
            column(self.text(Label::VatOutputCollected), 28, Align::Right),
            column(self.text(Label::VatInputPaid), 28, Align::Right),
            column(self.text(Label::ColumnNet), 28, Align::Right),
            column(self.text(Label::ColumnStatus), 34, Align::Left),
        ];
        let mut rows: Vec<TableRow> = report
            .months
            .iter()
            .map(|month| {
                row(
                    RowKind::Item,
                    vec![
                        month.period.label.clone(),
                        self.money(month.output_collected),
                        self.money(month.input_paid),
                        self.money(month.net),
                        month.net_label.clone(),
                    ],
                )
            })
            .collect();
        rows.push(row(
            RowKind::Total,
            vec![
                self.text(Label::Totals),
                self.money(report.output_collected),
                self.money(report.input_paid),
                self.money(report.net),
                report.net_label.clone(),
            ],
        ));
        let months = DataTable {
            title: self.text(Label::PdfByMonth),
            columns,
            rows,
            compact: false,
        };
        let pending = DataTable {
            title: format!("{} {}", self.text(Label::PdfPending), self.as_of_words()),
            columns: vec![
                column(self.text(Label::ColumnItem), 0, Align::Left),
                column(self.text(Label::ColumnAmount), 28, Align::Right),
            ],
            rows: vec![
                row(
                    RowKind::Item,
                    vec![
                        self.text(Label::VatOutputPending),
                        self.money(report.output_pending),
                    ],
                ),
                row(
                    RowKind::Item,
                    vec![
                        self.text(Label::VatInputPending),
                        self.money(report.input_pending),
                    ],
                ),
            ],
            compact: false,
        };
        VatPdfData {
            frame: self.period_frame(Label::VatTitle),
            headings: self.headings(),
            kpis: vec![collected, paid, net],
            months,
            pending,
        }
    }

    /// Receivables or payables: the total, the ageing by bucket and by contact, and every item.
    fn open_items(
        &self,
        report: &OpenItemsReport,
        kind: OpenItemKind,
    ) -> Result<OpenItemsPdfData, ApiError> {
        let title = match kind {
            OpenItemKind::Receivable => Label::ReceivablesTitle,
            OpenItemKind::Payable => Label::PayablesTitle,
        };
        let total = self.card(self.text(Label::TotalOutstanding), report.total);

        let mut rows: Vec<TableRow> = report
            .buckets
            .iter()
            .map(|bucket| {
                row(
                    RowKind::Item,
                    vec![
                        bucket.label.clone(),
                        bucket.items.to_string(),
                        self.money(bucket.amount),
                    ],
                )
            })
            .collect();
        rows.push(row(
            RowKind::Total,
            vec![
                self.text(Label::Totals),
                sum(report.buckets.iter().map(|bucket| bucket.items))?.to_string(),
                self.money(report.total),
            ],
        ));
        let buckets = DataTable {
            title: self.text(Label::PdfByAgeing),
            columns: vec![
                column(self.text(Label::ColumnAgeing), 0, Align::Left),
                column(self.text(Label::ColumnItems), 18, Align::Right),
                column(self.text(Label::ColumnAmount), 28, Align::Right),
            ],
            rows,
            compact: false,
        };

        let mut columns = vec![column(self.text(Label::ColumnContact), 0, Align::Left)];
        for bucket in &report.buckets {
            columns.push(column(bucket.label.clone(), 22, Align::Right));
        }
        columns.push(column(self.text(Label::TotalOutstanding), 25, Align::Right));
        let mut rows: Vec<TableRow> = report
            .contacts
            .iter()
            .map(|contact| {
                let mut cells = vec![contact.contact.clone()];
                cells.extend(contact.buckets.iter().map(|b| self.money(b.amount)));
                cells.push(self.money(contact.total));
                row(RowKind::Item, cells)
            })
            .collect();
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        let mut cells = vec![self.text(Label::Totals)];
        cells.extend(report.buckets.iter().map(|b| self.money(b.amount)));
        cells.push(self.money(report.total));
        rows.push(row(RowKind::Total, cells));
        let contacts = DataTable {
            title: self.text(Label::PdfByContact),
            columns,
            rows,
            compact: true,
        };

        let columns = vec![
            column(self.text(Label::ColumnContact), 0, Align::Left),
            column(self.text(Label::ColumnDate), 20, Align::Left),
            column(self.text(Label::ColumnDueDate), 20, Align::Left),
            column(self.text(Label::ColumnDaysOverdue), 15, Align::Right),
            column(self.text(Label::ColumnCurrency), 15, Align::Left),
            column(self.text(Label::ColumnOutstanding), 24, Align::Right),
            column(self.text(Label::ColumnOutstandingBase), 26, Align::Right),
        ];
        let mut rows = Vec::with_capacity(report.rows.len() + 1);
        for item in &report.rows {
            rows.push(row(
                RowKind::Item,
                vec![
                    item.contact
                        .clone()
                        .unwrap_or_else(|| self.text(Label::NoContact)),
                    short_date(item.document_date),
                    item.due_date.map_or_else(|| "—".to_owned(), short_date),
                    item.days_overdue
                        .map_or_else(|| "—".to_owned(), |days| days.to_string()),
                    item.currency.clone(),
                    self.money_in(item.outstanding, currency(&item.currency)?),
                    self.money(item.outstanding_base),
                ],
            ));
        }
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        let mut cells = vec![String::new(); columns.len()];
        cells[0] = self.text(Label::Totals);
        cells[columns.len() - 1] = self.money(report.total);
        rows.push(row(RowKind::Total, cells));
        let items = DataTable {
            title: self.text(Label::PdfOpenItems),
            columns,
            rows,
            compact: false,
        };
        Ok(OpenItemsPdfData {
            frame: self.as_of_frame(title),
            headings: self.headings(),
            kpis: vec![total],
            buckets,
            contacts,
            items,
        })
    }

    /// Money accounts: each account's balances and flows, then its movements.
    fn money_accounts(
        &self,
        report: &MoneyAccountsReport,
    ) -> Result<MoneyAccountsPdfData, ApiError> {
        let lang = self.lang();
        let columns = vec![
            column(self.text(Label::ColumnAccount), 0, Align::Left),
            column(self.text(Label::ColumnCurrency), 15, Align::Left),
            column(self.text(Label::ColumnOpening), 22, Align::Right),
            column(self.text(Label::ColumnInflows), 22, Align::Right),
            column(self.text(Label::ColumnOutflows), 22, Align::Right),
            column(self.text(Label::ColumnClosing), 22, Align::Right),
            column(self.text(Label::ColumnClosingBase), 24, Align::Right),
        ];
        let mut rows = Vec::with_capacity(report.accounts.len() + 1);
        let mut movements = Vec::new();
        for account in &report.accounts {
            let own = currency(&account.currency)?;
            rows.push(row(
                RowKind::Item,
                vec![
                    account.name.clone(),
                    account.currency.clone(),
                    self.money_in(account.opening, own),
                    self.money_in(account.inflows, own),
                    self.money_in(account.outflows, own),
                    self.money_in(account.closing, own),
                    self.money(account.closing_base),
                ],
            ));
            if account.movements.is_empty() {
                continue;
            }
            movements.push(DataTable {
                title: format!("{} · {}", text(lang, Label::PdfMovements), account.name),
                columns: vec![
                    column(self.text(Label::ColumnDate), 20, Align::Left),
                    column(self.text(Label::ColumnKind), 34, Align::Left),
                    column(self.text(Label::ColumnMemo), 0, Align::Left),
                    column(self.text(Label::ColumnAmount), 26, Align::Right),
                ],
                rows: account
                    .movements
                    .iter()
                    .map(|movement| {
                        let kind = OperationKind::from_key(&movement.kind).map_or_else(
                            || {
                                tracing::warn!(
                                    kind = %movement.kind,
                                    "a money movement has an unknown operation kind, printing its key"
                                );
                                movement.kind.clone()
                            },
                            |kind| self.text(operation_kind_label(kind)),
                        );
                        row(
                            RowKind::Item,
                            vec![
                                short_date(movement.date),
                                kind,
                                movement.memo.clone(),
                                self.money_in(movement.amount, own),
                            ],
                        )
                    })
                    .collect(),
                compact: false,
            });
        }
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        let mut cells = vec![String::new(); columns.len()];
        cells[0] = self.text(Label::Totals);
        cells[columns.len() - 1] = self.money(sum(report.accounts.iter().map(|a| a.closing_base))?);
        rows.push(row(RowKind::Total, cells));
        let mut notes = Vec::new();
        if report.movements_truncated {
            notes.push(self.text(Label::NoteMovementsTruncated));
        }
        Ok(MoneyAccountsPdfData {
            frame: self.period_frame(Label::MoneyAccountsTitle),
            balances: DataTable {
                title: format!("{} {}", self.text(Label::PdfBalances), self.as_of_words()),
                columns,
                rows,
                compact: true,
            },
            movements,
            notes,
        })
    }

    /// Fixed assets: the totals, then each asset at the date. A disposed asset is no longer held,
    /// so it is left out of the cost, accumulated depreciation and book value totals, and its
    /// row shows no book value; its depreciation of the period still counts, since it was an
    /// expense of the period before the disposal.
    fn fixed_assets(&self, report: &FixedAssetsReport) -> Result<FixedAssetsPdfData, ApiError> {
        let disposed = |asset: &&FixedAssetRowDto| asset.status == AssetState::Disposed.key();
        let held = || report.rows.iter().filter(|asset| !disposed(asset));
        let cost = sum(held().map(|a| a.cost))?;
        let accumulated = sum(held().map(|a| a.accumulated))?;
        let book_value = sum(held().map(|a| a.book_value))?;
        let in_period = sum(report.rows.iter().map(|a| a.depreciation_in_period))?;
        let kpis = vec![
            self.card(self.text(Label::TotalCost), cost),
            self.card(self.text(Label::ColumnAccumulated), accumulated),
            self.card(self.text(Label::ColumnBookValue), book_value),
            self.card(self.text(Label::ColumnDepreciationInPeriod), in_period),
        ];
        let columns = vec![
            column(self.text(Label::ColumnFixedAsset), 0, Align::Left),
            column(self.text(Label::ColumnCategory), 24, Align::Left),
            column(self.text(Label::ColumnAcquired), 19, Align::Left),
            column(self.text(Label::ColumnCost), 21, Align::Right),
            column(self.text(Label::ColumnAccumulated), 21, Align::Right),
            column(self.text(Label::ColumnBookValue), 21, Align::Right),
            column(
                self.text(Label::ColumnDepreciationInPeriod),
                21,
                Align::Right,
            ),
            column(self.text(Label::ColumnStatus), 20, Align::Left),
        ];
        let mut rows: Vec<TableRow> = report
            .rows
            .iter()
            .map(|asset| {
                let category = AssetCategory::from_key(&asset.category).map_or_else(
                    || {
                        tracing::warn!(
                            category = %asset.category,
                            "a fixed asset has an unknown category, printing its key"
                        );
                        asset.category.clone()
                    },
                    |category| self.text(asset_category_label(category)),
                );
                row(
                    RowKind::Item,
                    vec![
                        asset.name.clone(),
                        category,
                        short_date(asset.acquired_on),
                        self.money(asset.cost),
                        self.money(asset.accumulated),
                        if disposed(&asset) {
                            "—".to_owned()
                        } else {
                            self.money(asset.book_value)
                        },
                        self.money(asset.depreciation_in_period),
                        asset.status_label.clone(),
                    ],
                )
            })
            .collect();
        if rows.is_empty() {
            rows.push(self.no_data(columns.len()));
        }
        rows.push(row(
            RowKind::Total,
            vec![
                self.text(Label::Totals),
                String::new(),
                String::new(),
                self.money(cost),
                self.money(accumulated),
                self.money(book_value),
                self.money(in_period),
                String::new(),
            ],
        ));
        Ok(FixedAssetsPdfData {
            frame: self.period_frame(Label::FixedAssetsTitle),
            headings: self.headings(),
            kpis,
            assets: DataTable {
                title: upper_first(&self.as_of_words()),
                columns,
                rows,
                compact: true,
            },
        })
    }

    /// The package: the cover's frame and every report, and the income statement's Sankey.
    fn package(&self, built: &PackageBuilt) -> Result<(PackagePdfData, Option<String>), ApiError> {
        let (income_statement, sankey) = self.income(&built.income)?;
        let (expenses, notes) = &built.expenses;
        let sections = PackageSections {
            income_statement,
            expenses: self.expenses(expenses, notes),
            sales: self.sales(&built.sales),
            inventory: self.inventory(&built.inventory),
            vat: self.vat(&built.vat),
            receivables: self.open_items(&built.receivables, OpenItemKind::Receivable)?,
            payables: self.open_items(&built.payables, OpenItemKind::Payable)?,
            money_accounts: self.money_accounts(&built.money)?,
            fixed_assets: self.fixed_assets(&built.assets)?,
        };
        Ok((
            PackagePdfData {
                frame: self.period_frame(Label::PackageTitle),
                sections,
            },
            sankey,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_kind_has_its_own_text() {
        for lang in Lang::ALL {
            let mut seen = std::collections::HashSet::new();
            for kind in OperationKind::ALL {
                assert!(seen.insert(text(*lang, operation_kind_label(*kind))));
            }
        }
    }
}
