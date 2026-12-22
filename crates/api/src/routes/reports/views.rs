//! The printed body of each report (spec §8.3): its key figures, tables and notes, built from
//! the same report its JSON endpoint answers with. The report PDFs lay these bodies out under
//! their header, and the desktop app shows the very same bodies on its report screen, so the
//! app and the PDFs cannot drift apart (§4). Everything is printed in the report's language
//! and base currency, both of which the report carries.

use chrono::NaiveDate;
use gridflow_core::{AssetCategory, Currency, Quantity};
use gridflow_store::{OperationKind, ProductKind};
use serde::Serialize;

use super::{
    Better, ChangeDto, ExpensesReport, FixedAssetRowDto, FixedAssetsReport, InventoryReport,
    MoneyAccountsReport, OpenItemsReport, PeriodDto, SalesReport, SalesRowDto, SalesTotalsDto,
    VatReport, change, change_cell, kpi_changes,
};
use crate::error::ApiError;
use crate::reports::Note;
use crate::reports::build::assets::AssetState;
use crate::reports::format;
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::pdf::{Align, DataTable, KpiCard, RowKind, TableColumn, TableRow};

/// The expense breakdown: the total with its changes, and each level with its lines.
#[derive(Debug, Clone, Serialize)]
pub struct ExpensesBody {
    pub kpis: Vec<KpiCard>,
    pub levels: DataTable,
    pub notes: Vec<String>,
}

/// Sales: revenue, cost and gross profit, then the sales by category and by product.
#[derive(Debug, Clone, Serialize)]
pub struct SalesBody {
    pub kpis: Vec<KpiCard>,
    pub by_category: DataTable,
    pub by_product: DataTable,
}

/// The inventory: its value and the shrinkage, the stock at the date with a subtotal per product
/// kind, the shrinkage of the period and the unclassified adjustments (only when there are some).
#[derive(Debug, Clone, Serialize)]
pub struct InventoryBody {
    pub kpis: Vec<KpiCard>,
    pub stock: DataTable,
    pub shrinkage: DataTable,
    pub unclassified: Option<DataTable>,
}

/// VAT: collected, paid and the balance, month by month, and what is still pending.
#[derive(Debug, Clone, Serialize)]
pub struct VatBody {
    pub kpis: Vec<KpiCard>,
    pub months: DataTable,
    pub pending: DataTable,
}

/// Receivables or payables: the total, the ageing by bucket and by contact, and every item.
#[derive(Debug, Clone, Serialize)]
pub struct OpenItemsBody {
    pub kpis: Vec<KpiCard>,
    pub buckets: DataTable,
    pub contacts: DataTable,
    pub items: DataTable,
}

/// Money accounts: each account's balances and flows, then the movements of each account
/// that has any.
#[derive(Debug, Clone, Serialize)]
pub struct MoneyAccountsBody {
    pub balances: DataTable,
    pub movements: Vec<DataTable>,
    pub notes: Vec<String>,
}

/// Fixed assets: the totals, then each asset at the date.
#[derive(Debug, Clone, Serialize)]
pub struct FixedAssetsBody {
    pub kpis: Vec<KpiCard>,
    pub assets: DataTable,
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
pub fn upper_first(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "al 31 de marzo de 2027" / "as of March 31, 2027".
pub fn as_of_words(lang: Lang, date: NaiveDate) -> String {
    format!(
        "{} {}",
        text(lang, Label::PdfAsOf),
        format::date(date, lang)
    )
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

/// The printed name of a group of products of one kind.
pub fn product_kind_label(kind: ProductKind) -> Label {
    match kind {
        ProductKind::Resale => Label::KindResale,
        ProductKind::RawMaterial => Label::KindRawMaterial,
        ProductKind::FinishedGood => Label::KindFinishedGood,
        ProductKind::Service => Label::KindService,
    }
}

/// `22.5 kg`: a quantity in its product's own unit, or alone without one.
fn quantity_in(quantity: Quantity, unit: &str) -> String {
    if unit.is_empty() {
        quantity.to_string()
    } else {
        format!("{quantity} {unit}")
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
        OperationKind::Production => Label::OpProduction,
        OperationKind::CostCorrection => Label::OpCostCorrection,
    }
}

/// Prints the amounts of one report in its language and base currency.
struct Printer {
    lang: Lang,
    base: Currency,
}

impl Printer {
    fn new(lang: Lang, base: &str) -> Result<Printer, ApiError> {
        Ok(Printer {
            lang,
            base: currency(base)?,
        })
    }

    fn text(&self, label: Label) -> String {
        text(self.lang, label).to_owned()
    }

    /// An amount in the base currency.
    fn money(&self, amount: i64) -> String {
        format::money(amount, self.base, self.lang)
    }

    fn money_in(&self, amount: i64, currency: Currency) -> String {
        format::money(amount, currency, self.lang)
    }

    fn share(bp: Option<i64>) -> String {
        bp.map_or_else(|| "—".to_owned(), format::percent_bp)
    }

    fn as_of_words(&self, date: NaiveDate) -> String {
        as_of_words(self.lang, date)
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
pub fn expenses(report: &ExpensesReport) -> Result<ExpensesBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let mut columns = vec![
        column(p.text(Label::ColumnItem), 0, Align::Left),
        column(p.text(Label::ColumnAmount), 26, Align::Right),
        column(p.text(Label::ColumnShareOfTotal), 18, Align::Right),
    ];
    for period in comparison_periods(&report.previous_period, &report.last_year_period) {
        columns.push(column(period.label.clone(), 26, Align::Right));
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
    rows.push(row(
        RowKind::Total,
        cells(
            &total_label,
            report.total,
            whole,
            [&report.previous, &report.last_year],
        ),
    ));
    let mut card = p.card(total_label, report.total);
    card.changes = kpi_changes(
        p.lang,
        report.previous.as_ref(),
        report.last_year.as_ref(),
        Better::Lower,
    );
    Ok(ExpensesBody {
        kpis: vec![card],
        levels: DataTable {
            title: p.text(Label::PdfByLevel),
            columns,
            rows,
            compact: false,
        },
        notes: report
            .notes
            .iter()
            .filter_map(|key| Note::from_key(key))
            .map(|note| text(p.lang, note.label()).to_owned())
            .collect(),
    })
}

/// One sales table: a row per category or product, then the totals.
fn sales_table(
    p: &Printer,
    (title, name): (Label, Label),
    rows: &[SalesRowDto],
    totals: &SalesTotalsDto,
    periods: &[&PeriodDto],
) -> DataTable {
    let mut columns = vec![
        column(p.text(name), 0, Align::Left),
        column(p.text(Label::ColumnQuantity), 16, Align::Right),
        column(p.text(Label::Revenue), 25, Align::Right),
        column(p.text(Label::ColumnCost), 25, Align::Right),
        column(p.text(Label::GrossProfit), 25, Align::Right),
        column(p.text(Label::ColumnMargin), 14, Align::Right),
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
            p.money(sales.revenue),
            p.money(sales.cost),
            p.money(sales.gross_profit),
            Printer::share(sales.margin_bp),
        ];
        cells.extend(changes(&sales.previous, &sales.last_year));
        table_rows.push(row(RowKind::Item, cells));
    }
    if table_rows.is_empty() {
        table_rows.push(p.no_data(columns.len()));
    }
    let mut cells = vec![
        p.text(Label::Totals),
        String::new(),
        p.money(totals.revenue),
        p.money(totals.cost),
        p.money(totals.gross_profit),
        Printer::share(totals.margin_bp),
    ];
    cells.extend(changes(&totals.previous, &totals.last_year));
    table_rows.push(row(RowKind::Total, cells));
    DataTable {
        title: p.text(title),
        columns,
        rows: table_rows,
        compact: false,
    }
}

/// Sales: revenue, cost and gross profit, then the sales by category and by product.
pub fn sales(report: &SalesReport) -> Result<SalesBody, ApiError> {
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
    Ok(SalesBody {
        kpis: vec![revenue, cost, gross],
        by_category: sales_table(
            &p,
            (Label::PdfByCategory, Label::ColumnCategory),
            &report.by_category,
            totals,
            &periods,
        ),
        by_product: sales_table(
            &p,
            (Label::PdfByProduct, Label::ColumnProduct),
            &report.by_product,
            totals,
            &periods,
        ),
    })
}

/// The inventory: its value and the shrinkage, the stock at the date, the shrinkage of the
/// period and the unclassified adjustments. The stock is grouped by product kind, each group
/// closed by its subtotal; quantities carry their unit.
pub fn inventory(report: &InventoryReport) -> Result<InventoryBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let lang = p.lang;
    let mut value = p.card(p.text(Label::InventoryValue), report.total_value);
    if let Some(previous) = report.previous_total_value {
        value.changes = kpi_changes(
            lang,
            Some(&change(report.total_value, previous)),
            None,
            Better::Neither,
        );
    }
    let shrinkage = &report.shrinkage;
    let lost = p.card(shrinkage.label.clone(), shrinkage.total);

    let columns = vec![
        column(p.text(Label::ColumnProduct), 0, Align::Left),
        column(p.text(Label::ColumnSku), 26, Align::Left),
        column(p.text(Label::ColumnOnHand), 30, Align::Right),
        column(p.text(Label::ColumnUnitCost), 24, Align::Right),
        column(p.text(Label::ColumnValue), 28, Align::Right),
    ];
    let mut rows: Vec<TableRow> = Vec::new();
    for group in &report.by_kind {
        for stock in report.rows.iter().filter(|stock| stock.kind == group.kind) {
            rows.push(row(
                RowKind::Item,
                vec![
                    stock.name.clone(),
                    stock.sku.clone().unwrap_or_else(|| "—".to_owned()),
                    quantity_in(stock.on_hand, &stock.unit),
                    stock
                        .unit_cost
                        .map_or_else(|| "—".to_owned(), |cost| p.money(cost)),
                    p.money(stock.value),
                ],
            ));
        }
        rows.push(row(
            RowKind::Subtotal,
            vec![
                group.label.clone(),
                String::new(),
                String::new(),
                String::new(),
                p.money(group.value),
            ],
        ));
    }
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    rows.push(row(
        RowKind::Total,
        vec![
            p.text(Label::Totals),
            String::new(),
            String::new(),
            String::new(),
            p.money(report.total_value),
        ],
    ));
    let stock = DataTable {
        title: format!(
            "{} {}",
            text(lang, Label::PdfStock),
            p.as_of_words(report.as_of)
        ),
        columns,
        rows,
        compact: false,
    };

    let columns = vec![
        column(p.text(Label::ColumnProduct), 0, Align::Left),
        column(p.text(Label::ColumnQuantity), 30, Align::Right),
        column(p.text(Label::ColumnAmount), 28, Align::Right),
    ];
    let mut rows: Vec<TableRow> = shrinkage
        .rows
        .iter()
        .map(|lost| {
            row(
                RowKind::Item,
                vec![
                    lost.name.clone(),
                    quantity_in(lost.quantity, lost.unit.as_deref().unwrap_or_default()),
                    p.money(lost.amount),
                ],
            )
        })
        .collect();
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    rows.push(row(
        RowKind::Total,
        vec![
            p.text(Label::Totals),
            String::new(),
            p.money(shrinkage.total),
        ],
    ));
    let shrinkage_table = DataTable {
        title: format!("{} · {}", shrinkage.label, report.period.label),
        columns,
        rows,
        compact: false,
    };

    let unclassified = (!shrinkage.unclassified.is_empty()).then(|| DataTable {
        title: shrinkage.unclassified_label.clone(),
        columns: vec![
            column(p.text(Label::ColumnDate), 22, Align::Left),
            column(p.text(Label::ColumnProduct), 0, Align::Left),
            column(p.text(Label::ColumnQuantity), 30, Align::Right),
            column(p.text(Label::ColumnCostOut), 26, Align::Right),
            column(p.text(Label::ColumnValueIn), 26, Align::Right),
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
                        quantity_in(line.quantity, line.unit.as_deref().unwrap_or_default()),
                        p.money(line.cost_out),
                        p.money(line.value_in),
                    ],
                )
            })
            .collect(),
        compact: false,
    });
    Ok(InventoryBody {
        kpis: vec![value, lost],
        stock,
        shrinkage: shrinkage_table,
        unclassified,
    })
}

/// VAT: collected, paid and the balance, month by month, and what is still pending at the
/// report's date.
pub fn vat(report: &VatReport) -> Result<VatBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let collected = p.card(p.text(Label::VatOutputCollected), report.output_collected);
    let paid = p.card(p.text(Label::VatInputPaid), report.input_paid);
    let mut net = p.card(report.net_label.clone(), report.net);
    net.amount = p.money(report.net.abs());
    net.negative = false;
    net.changes = kpi_changes(
        p.lang,
        report.previous.as_ref(),
        report.last_year.as_ref(),
        Better::Neither,
    );

    let columns = vec![
        column(p.text(Label::ColumnMonth), 0, Align::Left),
        column(p.text(Label::VatOutputCollected), 28, Align::Right),
        column(p.text(Label::VatInputPaid), 28, Align::Right),
        column(p.text(Label::ColumnNet), 28, Align::Right),
        column(p.text(Label::ColumnStatus), 34, Align::Left),
    ];
    let mut rows: Vec<TableRow> = report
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
    rows.push(row(
        RowKind::Total,
        vec![
            p.text(Label::Totals),
            p.money(report.output_collected),
            p.money(report.input_paid),
            p.money(report.net),
            report.net_label.clone(),
        ],
    ));
    let months = DataTable {
        title: p.text(Label::PdfByMonth),
        columns,
        rows,
        compact: false,
    };
    let pending = DataTable {
        title: format!(
            "{} {}",
            p.text(Label::PdfPending),
            p.as_of_words(report.as_of)
        ),
        columns: vec![
            column(p.text(Label::ColumnItem), 0, Align::Left),
            column(p.text(Label::ColumnAmount), 28, Align::Right),
        ],
        rows: vec![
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
        ],
        compact: false,
    };
    Ok(VatBody {
        kpis: vec![collected, paid, net],
        months,
        pending,
    })
}

/// Receivables or payables: the total, the ageing by bucket and by contact, and every item.
pub fn open_items(report: &OpenItemsReport) -> Result<OpenItemsBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let total = p.card(p.text(Label::TotalOutstanding), report.total);

    let mut rows: Vec<TableRow> = report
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
    rows.push(row(
        RowKind::Total,
        vec![
            p.text(Label::Totals),
            sum(report.buckets.iter().map(|bucket| bucket.items))?.to_string(),
            p.money(report.total),
        ],
    ));
    let buckets = DataTable {
        title: p.text(Label::PdfByAgeing),
        columns: vec![
            column(p.text(Label::ColumnAgeing), 0, Align::Left),
            column(p.text(Label::ColumnItems), 18, Align::Right),
            column(p.text(Label::ColumnAmount), 28, Align::Right),
        ],
        rows,
        compact: false,
    };

    let mut columns = vec![column(p.text(Label::ColumnContact), 0, Align::Left)];
    for bucket in &report.buckets {
        columns.push(column(bucket.label.clone(), 22, Align::Right));
    }
    columns.push(column(p.text(Label::TotalOutstanding), 25, Align::Right));
    let mut rows: Vec<TableRow> = report
        .contacts
        .iter()
        .map(|contact| {
            let mut cells = vec![contact.contact.clone()];
            cells.extend(contact.buckets.iter().map(|b| p.money(b.amount)));
            cells.push(p.money(contact.total));
            row(RowKind::Item, cells)
        })
        .collect();
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    let mut cells = vec![p.text(Label::Totals)];
    cells.extend(report.buckets.iter().map(|b| p.money(b.amount)));
    cells.push(p.money(report.total));
    rows.push(row(RowKind::Total, cells));
    let contacts = DataTable {
        title: p.text(Label::PdfByContact),
        columns,
        rows,
        compact: true,
    };

    let columns = vec![
        column(p.text(Label::ColumnContact), 0, Align::Left),
        column(p.text(Label::ColumnDate), 20, Align::Left),
        column(p.text(Label::ColumnDueDate), 20, Align::Left),
        column(p.text(Label::ColumnDaysOverdue), 15, Align::Right),
        column(p.text(Label::ColumnCurrency), 15, Align::Left),
        column(p.text(Label::ColumnOutstanding), 24, Align::Right),
        column(p.text(Label::ColumnOutstandingBase), 26, Align::Right),
    ];
    let mut rows = Vec::with_capacity(report.rows.len() + 1);
    for item in &report.rows {
        rows.push(row(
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
                p.money_in(item.outstanding, currency(&item.currency)?),
                p.money(item.outstanding_base),
            ],
        ));
    }
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    let mut cells = vec![String::new(); columns.len()];
    cells[0] = p.text(Label::Totals);
    cells[columns.len() - 1] = p.money(report.total);
    rows.push(row(RowKind::Total, cells));
    let items = DataTable {
        title: p.text(Label::PdfOpenItems),
        columns,
        rows,
        compact: false,
    };
    Ok(OpenItemsBody {
        kpis: vec![total],
        buckets,
        contacts,
        items,
    })
}

/// Money accounts: each account's balances and flows, then its movements.
pub fn money_accounts(report: &MoneyAccountsReport) -> Result<MoneyAccountsBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let columns = vec![
        column(p.text(Label::ColumnAccount), 0, Align::Left),
        column(p.text(Label::ColumnCurrency), 15, Align::Left),
        column(p.text(Label::ColumnOpening), 22, Align::Right),
        column(p.text(Label::ColumnInflows), 22, Align::Right),
        column(p.text(Label::ColumnOutflows), 22, Align::Right),
        column(p.text(Label::ColumnClosing), 22, Align::Right),
        column(p.text(Label::ColumnClosingBase), 24, Align::Right),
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
                p.money_in(account.opening, own),
                p.money_in(account.inflows, own),
                p.money_in(account.outflows, own),
                p.money_in(account.closing, own),
                p.money(account.closing_base),
            ],
        ));
        if account.movements.is_empty() {
            continue;
        }
        movements.push(DataTable {
            title: format!("{} · {}", p.text(Label::PdfMovements), account.name),
            columns: vec![
                column(p.text(Label::ColumnDate), 20, Align::Left),
                column(p.text(Label::ColumnKind), 34, Align::Left),
                column(p.text(Label::ColumnMemo), 0, Align::Left),
                column(p.text(Label::ColumnAmount), 26, Align::Right),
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
                        |kind| p.text(operation_kind_label(kind)),
                    );
                    row(
                        RowKind::Item,
                        vec![
                            short_date(movement.date),
                            kind,
                            movement.memo.clone(),
                            p.money_in(movement.amount, own),
                        ],
                    )
                })
                .collect(),
            compact: false,
        });
    }
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    let mut cells = vec![String::new(); columns.len()];
    cells[0] = p.text(Label::Totals);
    cells[columns.len() - 1] = p.money(sum(report.accounts.iter().map(|a| a.closing_base))?);
    rows.push(row(RowKind::Total, cells));
    let mut notes = Vec::new();
    if report.movements_truncated {
        notes.push(p.text(Label::NoteMovementsTruncated));
    }
    Ok(MoneyAccountsBody {
        balances: DataTable {
            title: format!(
                "{} {}",
                p.text(Label::PdfBalances),
                p.as_of_words(report.as_of)
            ),
            columns,
            rows,
            compact: true,
        },
        movements,
        notes,
    })
}

/// Fixed assets: the totals, then each asset at the date. A disposed asset is no longer held,
/// so it is left out of the cost, accumulated depreciation and book value totals, and its row
/// shows no book value; its depreciation of the period still counts, since it was an expense
/// of the period before the disposal.
pub fn fixed_assets(report: &FixedAssetsReport) -> Result<FixedAssetsBody, ApiError> {
    let p = Printer::new(report.lang, &report.currency)?;
    let disposed = |asset: &&FixedAssetRowDto| asset.status == AssetState::Disposed.key();
    let held = || report.rows.iter().filter(|asset| !disposed(asset));
    let cost = sum(held().map(|a| a.cost))?;
    let accumulated = sum(held().map(|a| a.accumulated))?;
    let book_value = sum(held().map(|a| a.book_value))?;
    let in_period = sum(report.rows.iter().map(|a| a.depreciation_in_period))?;
    let kpis = vec![
        p.card(p.text(Label::TotalCost), cost),
        p.card(p.text(Label::ColumnAccumulated), accumulated),
        p.card(p.text(Label::ColumnBookValue), book_value),
        p.card(p.text(Label::ColumnDepreciationInPeriod), in_period),
    ];
    let columns = vec![
        column(p.text(Label::ColumnFixedAsset), 0, Align::Left),
        column(p.text(Label::ColumnCategory), 24, Align::Left),
        column(p.text(Label::ColumnAcquired), 19, Align::Left),
        column(p.text(Label::ColumnCost), 21, Align::Right),
        column(p.text(Label::ColumnAccumulated), 21, Align::Right),
        column(p.text(Label::ColumnBookValue), 21, Align::Right),
        column(p.text(Label::ColumnDepreciationInPeriod), 21, Align::Right),
        column(p.text(Label::ColumnStatus), 20, Align::Left),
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
                    if disposed(&asset) {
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
    if rows.is_empty() {
        rows.push(p.no_data(columns.len()));
    }
    rows.push(row(
        RowKind::Total,
        vec![
            p.text(Label::Totals),
            String::new(),
            String::new(),
            p.money(cost),
            p.money(accumulated),
            p.money(book_value),
            p.money(in_period),
            String::new(),
        ],
    ));
    Ok(FixedAssetsBody {
        kpis,
        assets: DataTable {
            title: upper_first(&p.as_of_words(report.as_of)),
            columns,
            rows,
            compact: true,
        },
    })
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
