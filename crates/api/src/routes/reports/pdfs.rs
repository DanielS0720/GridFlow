//! The data of each report PDF (spec §8.3), built from the same report its JSON endpoint answers
//! with, and of the package of every report. The body of each report (its key figures, tables
//! and notes) is the one [`super::views`] prints, which the desktop app shows too; this module
//! adds the page header around it. The templates of `templates/` only lay the data out.

use chrono::NaiveDate;
use gridflow_core::Currency;
use gridflow_core::sankey::SankeyNodeId;
use gridflow_store::{BusinessProfile, OpenItemKind};
use serde::Serialize;
use serde_json::Value;

use super::views::{
    self, ExpensesBody, FixedAssetsBody, InventoryBody, MoneyAccountsBody, OpenItemsBody,
    SalesBody, VatBody, as_of_words, upper_first,
};
use super::{
    Built, ExpensesReport, FixedAssetsReport, IncomeBuilt, IncomeHeadings, IncomeStatementPdfData,
    InventoryReport, MoneyAccountsReport, OpenItemsReport, PDF_SANKEY, PackageBuilt, Prepared,
    SalesReport, VatReport, draw_sankey, drawable_sankey, kpi_cards, pdf_notes, statement_table,
};
use crate::error::ApiError;
use crate::reports::format;
use crate::reports::i18n::{Label, Lang, text};
use crate::reports::pdf::{BusinessData, PageLabels, ReportFrame};
use crate::reports::svg::{SankeyStyle, Unavailable};
use crate::reports::{BrandColours, node_label};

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
    #[serde(flatten)]
    body: ExpensesBody,
}

/// What `templates/sales.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct SalesPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    #[serde(flatten)]
    body: SalesBody,
}

/// What `templates/inventory.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct InventoryPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    #[serde(flatten)]
    body: InventoryBody,
}

/// What `templates/vat.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct VatPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    #[serde(flatten)]
    body: VatBody,
}

/// What `templates/open_items.typ` reads, for receivables and for payables.
#[derive(Debug, Serialize)]
pub(super) struct OpenItemsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    #[serde(flatten)]
    body: OpenItemsBody,
}

/// What `templates/money_accounts.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct MoneyAccountsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    #[serde(flatten)]
    body: MoneyAccountsBody,
}

/// What `templates/fixed_assets.typ` reads.
#[derive(Debug, Serialize)]
pub(super) struct FixedAssetsPdfData {
    #[serde(flatten)]
    frame: ReportFrame,
    headings: KpiHeadings,
    #[serde(flatten)]
    body: FixedAssetsBody,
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

    fn frame(&self, title: Label, period: String, range: String) -> ReportFrame {
        let lang = self.lang();
        ReportFrame {
            lang: lang.key(),
            title: text(lang, title).to_owned(),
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
        let words = as_of_words(self.lang(), self.prepared.resolved.as_of);
        self.frame(title, upper_first(&words), String::new())
    }

    fn headings(&self) -> KpiHeadings {
        KpiHeadings {
            kpis: text(self.lang(), Label::PdfKeyFigures),
        }
    }

    /// The PDF data of `built`, as a JSON object, and the Sankey it shows, if any.
    pub(super) fn data(&self, built: &Built) -> Result<(Value, Option<String>), ApiError> {
        let (data, sankey) = match built {
            Built::Income(income) => {
                let (data, sankey) = self.income(income)?;
                (serde_json::to_value(data), sankey)
            }
            Built::Expenses(report) => (serde_json::to_value(self.expenses(report)?), None),
            Built::Sales(report) => (serde_json::to_value(self.sales(report)?), None),
            Built::Inventory(report) => (serde_json::to_value(self.inventory(report)?), None),
            Built::Vat(report) => (serde_json::to_value(self.vat(report)?), None),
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

    fn expenses(&self, report: &ExpensesReport) -> Result<ExpensesPdfData, ApiError> {
        Ok(ExpensesPdfData {
            frame: self.period_frame(Label::ExpensesTitle),
            headings: self.headings(),
            body: views::expenses(report)?,
        })
    }

    fn sales(&self, report: &SalesReport) -> Result<SalesPdfData, ApiError> {
        Ok(SalesPdfData {
            frame: self.period_frame(Label::SalesTitle),
            headings: self.headings(),
            body: views::sales(report)?,
        })
    }

    fn inventory(&self, report: &InventoryReport) -> Result<InventoryPdfData, ApiError> {
        Ok(InventoryPdfData {
            frame: self.period_frame(Label::InventoryTitle),
            headings: self.headings(),
            body: views::inventory(report)?,
        })
    }

    fn vat(&self, report: &VatReport) -> Result<VatPdfData, ApiError> {
        Ok(VatPdfData {
            frame: self.period_frame(Label::VatTitle),
            headings: self.headings(),
            body: views::vat(report)?,
        })
    }

    fn open_items(
        &self,
        report: &OpenItemsReport,
        kind: OpenItemKind,
    ) -> Result<OpenItemsPdfData, ApiError> {
        let title = match kind {
            OpenItemKind::Receivable => Label::ReceivablesTitle,
            OpenItemKind::Payable => Label::PayablesTitle,
        };
        Ok(OpenItemsPdfData {
            frame: self.as_of_frame(title),
            headings: self.headings(),
            body: views::open_items(report)?,
        })
    }

    fn money_accounts(
        &self,
        report: &MoneyAccountsReport,
    ) -> Result<MoneyAccountsPdfData, ApiError> {
        Ok(MoneyAccountsPdfData {
            frame: self.period_frame(Label::MoneyAccountsTitle),
            body: views::money_accounts(report)?,
        })
    }

    fn fixed_assets(&self, report: &FixedAssetsReport) -> Result<FixedAssetsPdfData, ApiError> {
        Ok(FixedAssetsPdfData {
            frame: self.period_frame(Label::FixedAssetsTitle),
            headings: self.headings(),
            body: views::fixed_assets(report)?,
        })
    }

    /// The package: the cover's frame and every report, and the income statement's Sankey.
    fn package(&self, built: &PackageBuilt) -> Result<(PackagePdfData, Option<String>), ApiError> {
        let (income_statement, sankey) = self.income(&built.income)?;
        let sections = PackageSections {
            income_statement,
            expenses: self.expenses(&built.expenses)?,
            sales: self.sales(&built.sales)?,
            inventory: self.inventory(&built.inventory)?,
            vat: self.vat(&built.vat)?,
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
