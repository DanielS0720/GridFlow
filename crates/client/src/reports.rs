//! The reports: JSON answers, and the PDF and PNG downloads.

use std::time::Duration;

use gridflow_api::reports::query::{ReportQuery, SankeyPngQuery};
use gridflow_api::routes::reports::{
    ExpensesReport, FixedAssetsReport, IncomeStatementReport, InventoryReport, MoneyAccountsReport,
    OpenItemsReport, SalesReport, VatReport,
};
use reqwest::header::CONTENT_TYPE;

use crate::disposition::attachment_name;
use crate::{ApiClient, ClientError, On401, transport_error};

/// How long a whole report download may take, body included.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// A report PDF the server can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFile {
    IncomeStatement,
    Expenses,
    Sales,
    Inventory,
    Vat,
    Receivables,
    Payables,
    MoneyAccounts,
    FixedAssets,
    /// All the reports in one document.
    Package,
}

impl ReportFile {
    /// The endpoint of this PDF under `/api/v1/`, such as `reports/vat/pdf`.
    pub fn pdf_path(self) -> &'static str {
        match self {
            ReportFile::IncomeStatement => "reports/income-statement/pdf",
            ReportFile::Expenses => "reports/expenses/pdf",
            ReportFile::Sales => "reports/sales/pdf",
            ReportFile::Inventory => "reports/inventory/pdf",
            ReportFile::Vat => "reports/vat/pdf",
            ReportFile::Receivables => "reports/receivables/pdf",
            ReportFile::Payables => "reports/payables/pdf",
            ReportFile::MoneyAccounts => "reports/money-accounts/pdf",
            ReportFile::FixedAssets => "reports/fixed-assets/pdf",
            ReportFile::Package => "reports/package/pdf",
        }
    }

    /// The name used when the server suggests none, such as `income-statement.pdf`.
    fn fallback_name(self) -> String {
        let report = self.pdf_path().split('/').nth(1).unwrap_or("report");
        format!("{report}.pdf")
    }
}

/// A file downloaded from the server, held in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// The name the server suggests, reduced to a file name with no folders. Without one it is
    /// `<report>.pdf` (such as `income-statement.pdf`) or `sankey.png`.
    pub file_name: String,
    /// The server's `Content-Type`: `application/pdf` or `image/png`.
    pub media_type: String,
    pub bytes: Vec<u8>,
}

impl ApiClient {
    /// `GET /reports/income-statement`: the income statement of a period, with its Sankey model.
    pub async fn income_statement(
        &self,
        query: &ReportQuery,
    ) -> Result<IncomeStatementReport, ClientError> {
        self.get_with("reports/income-statement", query).await
    }

    /// `GET /reports/expenses`: the expense breakdown of a period.
    pub async fn expenses_report(
        &self,
        query: &ReportQuery,
    ) -> Result<ExpensesReport, ClientError> {
        self.get_with("reports/expenses", query).await
    }

    /// `GET /reports/sales`: sales by category and product.
    pub async fn sales_report(&self, query: &ReportQuery) -> Result<SalesReport, ClientError> {
        self.get_with("reports/sales", query).await
    }

    /// `GET /reports/vat`: VAT charged and creditable, month by month.
    pub async fn vat_report(&self, query: &ReportQuery) -> Result<VatReport, ClientError> {
        self.get_with("reports/vat", query).await
    }

    /// `GET /reports/inventory`: stock and its value at a date.
    pub async fn inventory_report(
        &self,
        query: &ReportQuery,
    ) -> Result<InventoryReport, ClientError> {
        self.get_with("reports/inventory", query).await
    }

    /// `GET /reports/receivables`: what customers owe, aged by due date.
    pub async fn receivables_report(
        &self,
        query: &ReportQuery,
    ) -> Result<OpenItemsReport, ClientError> {
        self.get_with("reports/receivables", query).await
    }

    /// `GET /reports/payables`: what the business owes, aged by due date.
    pub async fn payables_report(
        &self,
        query: &ReportQuery,
    ) -> Result<OpenItemsReport, ClientError> {
        self.get_with("reports/payables", query).await
    }

    /// `GET /reports/money-accounts`: balances and movements of the money accounts.
    pub async fn money_accounts_report(
        &self,
        query: &ReportQuery,
    ) -> Result<MoneyAccountsReport, ClientError> {
        self.get_with("reports/money-accounts", query).await
    }

    /// `GET /reports/fixed-assets`: fixed assets and their depreciation at a date.
    pub async fn fixed_assets_report(
        &self,
        query: &ReportQuery,
    ) -> Result<FixedAssetsReport, ClientError> {
        self.get_with("reports/fixed-assets", query).await
    }

    /// Downloads the PDF of `file` for `query`. The whole document is held in memory; the request
    /// may take up to 120 s. A server busy rendering other reports is
    /// [`ClientError::Busy`] with its `Retry-After`.
    pub async fn download_pdf(
        &self,
        file: ReportFile,
        query: &ReportQuery,
    ) -> Result<Download, ClientError> {
        let request = self
            .request(reqwest::Method::GET, file.pdf_path())?
            .query(query);
        self.download(request, &file.fallback_name()).await
    }

    /// Downloads the income statement's Sankey as a PNG of `scale` pixels per drawing px (1 to 3;
    /// the drawing is 1200 × 600 px), for `query`. See [`ApiClient::download_pdf`] for the limits.
    pub async fn sankey_png(
        &self,
        query: &ReportQuery,
        scale: u32,
    ) -> Result<Download, ClientError> {
        let size = SankeyPngQuery {
            scale: Some(scale),
            ..SankeyPngQuery::default()
        };
        let request = self
            .request(reqwest::Method::GET, "reports/income-statement/sankey.png")?
            .query(query)
            .query(&size);
        self.download(request, "sankey.png").await
    }

    async fn download(
        &self,
        request: reqwest::RequestBuilder,
        fallback_name: &str,
    ) -> Result<Download, ClientError> {
        let response = self
            .send(request.timeout(DOWNLOAD_TIMEOUT), On401::Unauthenticated)
            .await?;
        let file_name =
            attachment_name(response.headers()).unwrap_or_else(|| fallback_name.to_owned());
        let media_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response.bytes().await.map_err(transport_error)?.to_vec();
        Ok(Download {
            file_name,
            media_type,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [ReportFile; 10] = [
        ReportFile::IncomeStatement,
        ReportFile::Expenses,
        ReportFile::Sales,
        ReportFile::Inventory,
        ReportFile::Vat,
        ReportFile::Receivables,
        ReportFile::Payables,
        ReportFile::MoneyAccounts,
        ReportFile::FixedAssets,
        ReportFile::Package,
    ];

    #[test]
    fn pdf_paths_are_distinct_report_endpoints() {
        for file in ALL {
            let path = file.pdf_path();
            assert!(
                path.starts_with("reports/") && path.ends_with("/pdf"),
                "{path}"
            );
        }
        let mut paths: Vec<_> = ALL.iter().map(|file| file.pdf_path()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), ALL.len());
    }

    #[test]
    fn fallback_names_follow_the_report() {
        assert_eq!(
            ReportFile::IncomeStatement.fallback_name(),
            "income-statement.pdf"
        );
        assert_eq!(
            ReportFile::MoneyAccounts.fallback_name(),
            "money-accounts.pdf"
        );
        assert_eq!(ReportFile::Package.fallback_name(), "package.pdf");
    }

    #[test]
    fn the_report_query_goes_in_the_query_string() {
        let client = ApiClient::new(url::Url::parse("http://127.0.0.1:1/").unwrap()).unwrap();
        let query = ReportQuery {
            year: Some(2026),
            month: Some(3),
            ..ReportQuery::default()
        };
        let size = SankeyPngQuery {
            scale: Some(2),
            ..SankeyPngQuery::default()
        };
        let request = client
            .request(reqwest::Method::GET, "reports/income-statement/sankey.png")
            .unwrap()
            .query(&query)
            .query(&size)
            .build()
            .unwrap();
        assert_eq!(
            request.url().as_str(),
            "http://127.0.0.1:1/api/v1/reports/income-statement/sankey.png?year=2026&month=3&scale=2"
        );
    }
}
