//! The nine JSON reports at once, built by the same code as their handlers, for comparing two
//! copies of one business (the move to PostgreSQL). It has no route.

use std::collections::BTreeMap;

use gridflow_store::OpenItemKind;
use serde::Serialize;

use super::{
    Prepared, account_names, assets_report, describe_new_products, expenses_report, income_report,
    inventory_report, money_report, open_items_report, products, sales_report, vat_report,
};
use crate::AppState;
use crate::error::ApiError;
use crate::reports::query::{ReportKind, ReportQuery};

fn value(report: impl Serialize) -> Result<serde_json::Value, ApiError> {
    serde_json::to_value(report)
        .map_err(|error| ApiError::Backend(format!("cannot serialise a report: {error}")))
}

/// `income_statement`, `expenses`, `sales`, `vat`, `inventory`, `receivables`, `payables`,
/// `money_accounts` and `fixed_assets` for `query`, each as its handler answers it: the same
/// preparation and one snapshot per report.
pub async fn json_reports(
    state: &AppState,
    query: ReportQuery,
) -> Result<BTreeMap<&'static str, serde_json::Value>, ApiError> {
    let mut reports = BTreeMap::new();

    let prepared = Prepared::new(state, query.clone(), ReportKind::Flow).await?;
    let mut reader = state.store.read_snapshot().await?;
    let built = income_report(reader.as_mut(), &prepared).await?;
    drop(reader);
    reports.insert("income_statement", value(built.report)?);

    let prepared = Prepared::new(state, query.clone(), ReportKind::Flow).await?;
    let mut reader = state.store.read_snapshot().await?;
    let (report, _) = expenses_report(reader.as_mut(), &prepared).await?;
    drop(reader);
    reports.insert("expenses", value(report)?);

    let prepared = Prepared::new(state, query.clone(), ReportKind::Flow).await?;
    let names = products(state).await?;
    let mut reader = state.store.read_snapshot().await?;
    let report = sales_report(reader.as_mut(), &prepared, &names).await?;
    drop(reader);
    reports.insert("sales", value(report)?);

    let prepared = Prepared::new(state, query.clone(), ReportKind::Flow).await?;
    let mut reader = state.store.read_snapshot().await?;
    let report = vat_report(reader.as_mut(), &prepared).await?;
    drop(reader);
    reports.insert("vat", value(report)?);

    let prepared = Prepared::new(state, query.clone(), ReportKind::PointInTime).await?;
    let names = products(state).await?;
    let mut reader = state.store.read_snapshot().await?;
    let mut report = inventory_report(reader.as_mut(), &prepared, &names).await?;
    drop(reader);
    describe_new_products(state, &mut report, &names).await?;
    reports.insert("inventory", value(report)?);

    for (name, kind) in [
        ("receivables", OpenItemKind::Receivable),
        ("payables", OpenItemKind::Payable),
    ] {
        let prepared = Prepared::new(state, query.clone(), ReportKind::PointInTime).await?;
        let mut reader = state.store.read_snapshot().await?;
        let report = open_items_report(reader.as_mut(), &prepared, kind).await?;
        drop(reader);
        reports.insert(name, value(report)?);
    }

    let prepared = Prepared::new(state, query.clone(), ReportKind::PointInTime).await?;
    let accounts = account_names(state).await?;
    let mut reader = state.store.read_snapshot().await?;
    let report = money_report(reader.as_mut(), &prepared, &accounts).await?;
    drop(reader);
    reports.insert("money_accounts", value(report)?);

    let prepared = Prepared::new(state, query, ReportKind::PointInTime).await?;
    let mut reader = state.store.read_snapshot().await?;
    let report = assets_report(reader.as_mut(), &prepared).await?;
    drop(reader);
    reports.insert("fixed_assets", value(report)?);

    Ok(reports)
}
