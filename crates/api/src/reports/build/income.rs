//! The income statement of a range, from one report snapshot.

use gridflow_core::{
    CoreError, DateRange, IncomeStatement, IsrConfig, TaxRegime, estimate_isr,
    projected_depreciation,
};
use gridflow_store::{BusinessSettings, ReportReader};

use crate::error::ApiError;

/// A failure of the report math on stored data: the books themselves are inconsistent, which is
/// a server fault, not something the request got wrong.
pub(crate) fn data_error(what: &str, error: CoreError) -> ApiError {
    ApiError::Backend(format!("{what}: {error}"))
}

/// The depreciation of `range` that the period close has not posted yet, over the fixed assets
/// in force at `range.to` that are not disposed by then (a disposal posts every month due before
/// it). Each asset projects from the depreciation posted up to that date
/// (`accumulated_at`, `depreciated_through_at`), so a month posted inside the range is in the
/// ledger totals and is not counted twice.
pub async fn unposted_depreciation(
    reader: &mut dyn ReportReader,
    range: DateRange,
) -> Result<i64, ApiError> {
    let mut total = 0i64;
    for at in reader.fixed_assets_at(range.to).await? {
        if at.disposed_on.is_some() {
            continue;
        }
        let months = projected_depreciation(
            at.asset.cost_base,
            at.accumulated_at,
            at.asset.annual_rate_bp,
            at.asset.in_service_date,
            at.depreciated_through_at,
            range,
        )
        .map_err(|error| data_error("projected depreciation", error))?;
        for (_, amount) in months {
            total = total
                .checked_add(amount)
                .ok_or_else(|| data_error("projected depreciation", CoreError::Overflow))?;
        }
    }
    Ok(total)
}

/// The tax regime of `settings` normalised for its base currency, or `None` when the stored row
/// breaks the rules (it was edited by hand): the report then has no estimate and says so.
pub fn isr_config(settings: &BusinessSettings) -> Option<IsrConfig> {
    settings.isr.validate(settings.base_currency).ok()
}

/// The cash income of `range` per calendar month piece (RESICO's monthly basis).
async fn cash_income_by_month(
    reader: &mut dyn ReportReader,
    range: DateRange,
) -> Result<Vec<(DateRange, i64)>, ApiError> {
    let days = reader.cash_income(range).await?;
    let mut months = Vec::new();
    for month in range.months() {
        let mut sum = 0i64;
        for (_, amount) in days
            .iter()
            .filter(|(day, _)| month.from <= *day && *day <= month.to)
        {
            sum = sum
                .checked_add(*amount)
                .ok_or_else(|| data_error("monthly cash income", CoreError::Overflow))?;
        }
        months.push((month, sum));
    }
    Ok(months)
}

/// The income statement of `range`, read from one snapshot:
///
/// - the ledger totals of the range ([`ReportReader::account_totals`]);
/// - plus the unposted depreciation of the active fixed assets ([`unposted_depreciation`]);
/// - with the ISR estimate of the settings' regime applied (owner decision D3-A): for RESICO
///   from [`ReportReader::cash_income`] summed per calendar month, for the rate-based regimes
///   from revenue or operating profit. Without a regime, or with a stored regime that fails
///   [`IsrConfig::validate`], there is no estimate and the recorded ISR is subtracted.
///
/// Only the snapshot is read: the caller reads the settings before opening it.
pub async fn income_statement(
    reader: &mut dyn ReportReader,
    settings: &BusinessSettings,
    range: DateRange,
) -> Result<IncomeStatement, ApiError> {
    let totals = reader.account_totals(range).await?;
    let unposted = unposted_depreciation(reader, range).await?;
    let mut statement = IncomeStatement::build(range, &totals, unposted)
        .map_err(|error| data_error("income statement", error))?;
    let estimate = match isr_config(settings) {
        Some(config) => {
            let cash = if config.regime == TaxRegime::ResicoPf {
                cash_income_by_month(reader, range).await?
            } else {
                Vec::new()
            };
            estimate_isr(
                &config,
                statement.revenue.total,
                statement.operating_profit,
                &cash,
            )
        }
        None => None,
    };
    statement
        .apply_isr(estimate)
        .map_err(|error| data_error("isr estimate", error))?;
    Ok(statement)
}
