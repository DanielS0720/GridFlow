//! Fixed assets at a date with their depreciation, from one report snapshot.

use std::collections::HashMap;

use chrono::NaiveDate;
use gridflow_core::{CoreError, DateRange, projected_depreciation};
use gridflow_store::{FixedAssetAt, OperationKind, ReportReader};
use uuid::Uuid;

use super::income::data_error;
use crate::error::ApiError;

/// Where a fixed asset stands on the report's date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetState {
    /// In use with something left to depreciate.
    Active,
    /// A disposal is in force on the date.
    Disposed,
    /// In use, with its whole cost depreciated.
    FullyDepreciated,
}

impl AssetState {
    /// The stable key. Never change an existing value.
    pub fn key(self) -> &'static str {
        match self {
            AssetState::Active => "active",
            AssetState::Disposed => "disposed",
            AssetState::FullyDepreciated => "fully_depreciated",
        }
    }
}

/// One fixed asset of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFigures {
    pub at: FixedAssetAt,
    /// The depreciation up to the report's date, unposted months included.
    pub accumulated: i64,
    /// `cost − accumulated`.
    pub book_value: i64,
    pub depreciation_in_period: i64,
    pub state: AssetState,
}

fn overflow() -> ApiError {
    data_error("fixed asset depreciation", CoreError::Overflow)
}

/// The depreciation of `at` not posted yet, for the months of `range`, as on the income
/// statement: nothing for an asset disposed by then.
fn projected(at: &FixedAssetAt, range: DateRange) -> Result<i64, ApiError> {
    if at.disposed_on.is_some() {
        return Ok(0);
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
    months
        .into_iter()
        .try_fold(0i64, |sum, (_, amount)| sum.checked_add(amount))
        .ok_or_else(overflow)
}

/// The fixed assets in force at the end of `as_of` ([`ReportReader::fixed_assets_at`]), by
/// name compared byte by byte, then id. For each:
///
/// - `accumulated` = `accumulated_at(as_of)` + the depreciation projected for the month ends
///   after `depreciated_through_at(as_of)` up to `as_of`; nothing is projected for an asset
///   disposed by `as_of`, because its disposal posted every month due before it.
/// - `depreciation_in_period` = the depreciation lines posted in `range` (signed as
///   [`ReportReader::report_lines`] signs them) + the depreciation projected for the month ends
///   of `range`, from the asset as it stood at `range.to` (`accumulated_at(range.to)`,
///   `depreciated_through_at(range.to)`), unless it is disposed by then. The projection starts
///   after the last month posted by `range.to`, so no month is counted twice, and the sum over
///   the assets is the depreciation line of the income statement of `range`.
/// - `state`: disposed when a disposal is in force on `as_of`, fully depreciated when
///   `accumulated` reaches the cost, active otherwise.
pub async fn fixed_assets(
    reader: &mut dyn ReportReader,
    as_of: NaiveDate,
    range: DateRange,
) -> Result<Vec<AssetFigures>, ApiError> {
    let assets = reader.fixed_assets_at(as_of).await?;
    let mut in_period: HashMap<Uuid, i64> = HashMap::new();
    for line in reader
        .report_lines(range, &[OperationKind::Depreciation])
        .await?
    {
        let Some(asset) = line.line.fixed_asset_id else {
            continue;
        };
        let amount = i64::from(line.sign)
            .checked_mul(line.line.subtotal_base)
            .ok_or_else(overflow)?;
        let sum = in_period.entry(asset).or_insert(0);
        *sum = sum.checked_add(amount).ok_or_else(overflow)?;
    }
    for at in reader.fixed_assets_at(range.to).await? {
        let amount = projected(&at, range)?;
        let sum = in_period.entry(at.asset.id).or_insert(0);
        *sum = sum.checked_add(amount).ok_or_else(overflow)?;
    }

    let mut figures = Vec::with_capacity(assets.len());
    for at in assets {
        let to_date = DateRange::new(NaiveDate::MIN, as_of)
            .map_err(|error| data_error("fixed asset range", error))?;
        let accumulated = at
            .accumulated_at
            .checked_add(projected(&at, to_date)?)
            .ok_or_else(overflow)?;
        let book_value = at
            .asset
            .cost_base
            .checked_sub(accumulated)
            .ok_or_else(overflow)?;
        let state = if at.disposed_on.is_some() {
            AssetState::Disposed
        } else if accumulated >= at.asset.cost_base {
            AssetState::FullyDepreciated
        } else {
            AssetState::Active
        };
        figures.push(AssetFigures {
            depreciation_in_period: in_period.get(&at.asset.id).copied().unwrap_or(0),
            accumulated,
            book_value,
            state,
            at,
        });
    }
    figures.sort_by(|a, b| {
        (a.at.asset.name.as_bytes(), a.at.asset.id)
            .cmp(&(b.at.asset.name.as_bytes(), b.at.asset.id))
    });
    Ok(figures)
}
