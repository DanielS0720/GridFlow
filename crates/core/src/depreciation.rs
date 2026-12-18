use chrono::{Datelike, Months, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::{CoreError, DateRange, round_to_minor};

/// The kind of fixed asset, which only decides the suggested depreciation rate (spec §7.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetCategory {
    Computer,
    Furniture,
    Machinery,
    Vehicle,
    Other,
}

impl AssetCategory {
    /// Every category, in declaration order.
    pub const ALL: &'static [AssetCategory] = &[
        AssetCategory::Computer,
        AssetCategory::Furniture,
        AssetCategory::Machinery,
        AssetCategory::Vehicle,
        AssetCategory::Other,
    ];

    /// The stable snake_case string stored in the database. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            AssetCategory::Computer => "computer",
            AssetCategory::Furniture => "furniture",
            AssetCategory::Machinery => "machinery",
            AssetCategory::Vehicle => "vehicle",
            AssetCategory::Other => "other",
        }
    }

    /// The inverse of [`AssetCategory::key`].
    pub fn from_key(key: &str) -> Option<AssetCategory> {
        AssetCategory::ALL.iter().copied().find(|c| c.key() == key)
    }

    /// The suggested annual depreciation rate in basis points (1 bp = 0.01 %), from the maximum
    /// deductible rates of LISR art. 34: fr. III furniture and office equipment 10 %, fr. VI
    /// automobiles 25 %, fr. VII computer equipment 30 %. Machinery and other assets default to
    /// 10 %, because the art. 35 rates depend on the industry.
    ///
    /// These values are suggestions to confirm with an accountant (spec §7.9); the owner can
    /// edit the rate of each asset.
    pub fn default_rate_bp(self) -> u32 {
        match self {
            AssetCategory::Computer => 3000,
            AssetCategory::Furniture => 1000,
            AssetCategory::Machinery => 1000,
            AssetCategory::Vehicle => 2500,
            AssetCategory::Other => 1000,
        }
    }
}

/// One month of straight-line depreciation: `cost * rate_bp / 10_000 / 12`, rounded half away
/// from zero.
///
/// A `rate_bp` of 0 or above 10 000 (100 %) is [`CoreError::InvalidDepreciationRate`]; a
/// negative `cost` is [`CoreError::InvalidAmount`].
pub fn monthly_amount(cost: i64, rate_bp: u32) -> Result<i64, CoreError> {
    if rate_bp == 0 || rate_bp > 10_000 {
        return Err(CoreError::InvalidDepreciationRate);
    }
    if cost < 0 {
        return Err(CoreError::InvalidAmount);
    }
    let numerator = Decimal::from(cost)
        .checked_mul(Decimal::from(rate_bp))
        .ok_or(CoreError::Overflow)?;
    let value = numerator
        .checked_div(Decimal::from(120_000))
        .ok_or(CoreError::Overflow)?;
    round_to_minor(value, 0)
}

/// The last day of the month that `date` falls in, or `None` past the end of the calendar.
pub(crate) fn month_end(date: NaiveDate) -> Option<NaiveDate> {
    date.with_day(1)?
        .checked_add_months(Months::new(1))?
        .pred_opt()
}

/// The month-end dates a fixed asset still needs depreciation for.
///
/// Depreciation starts the month after `in_service` (spec §7.9) and covers each whole month
/// whose last day is on or before `through`, so a partial current month is left out. A month
/// whose last day is on or before `depreciated_through` is already posted and is skipped.
/// The dates come back in ascending order.
pub fn months_due(
    in_service: NaiveDate,
    depreciated_through: Option<NaiveDate>,
    through: NaiveDate,
) -> Vec<NaiveDate> {
    let mut due = Vec::new();
    let Some(first_month) = in_service
        .with_day(1)
        .and_then(|first| first.checked_add_months(Months::new(1)))
    else {
        return due;
    };
    let mut cursor = match depreciated_through.and_then(|done| done.with_day(1)) {
        Some(done_month) if done_month > first_month => done_month,
        _ => first_month,
    };
    while let Some(end) = month_end(cursor) {
        if end > through {
            break;
        }
        if depreciated_through.is_none_or(|done| end > done) {
            due.push(end);
        }
        match cursor.checked_add_months(Months::new(1)) {
            Some(next) => cursor = next,
            None => break,
        }
    }
    due
}

/// The depreciation to post for one month: `min(monthly_amount, cost - accumulated)`, so the
/// last month takes only what is left and the amount is never negative.
///
/// A negative `cost` or `accumulated`, or `accumulated > cost`, is [`CoreError::InvalidAmount`];
/// an invalid `rate_bp` is [`CoreError::InvalidDepreciationRate`].
pub fn depreciation_for(cost: i64, accumulated: i64, rate_bp: u32) -> Result<i64, CoreError> {
    if cost < 0 || accumulated < 0 || accumulated > cost {
        return Err(CoreError::InvalidAmount);
    }
    let monthly = monthly_amount(cost, rate_bp)?;
    Ok(monthly.min(cost - accumulated))
}

/// The depreciation of one fixed asset that is not posted yet, for the months inside `range`.
///
/// `accumulated` is the depreciation already posted, up to `depreciated_through`. It walks
/// [`months_due`] up to `range.to` and takes [`depreciation_for`] each month, carrying the
/// running total, so the months before `range.from` still use up part of the cost. It returns the
/// month ends from `range.from` on, each with its amount, in ascending order. A month with
/// nothing left to depreciate is left out, so the asset's last month takes only what is left and
/// no month after it appears.
///
/// The inputs are checked even when no month falls in the range: a negative `cost` or
/// `accumulated`, or `accumulated > cost`, is [`CoreError::InvalidAmount`], and an invalid
/// `rate_bp` is [`CoreError::InvalidDepreciationRate`].
pub fn projected_depreciation(
    cost: i64,
    accumulated: i64,
    rate_bp: u32,
    in_service: NaiveDate,
    depreciated_through: Option<NaiveDate>,
    range: DateRange,
) -> Result<Vec<(NaiveDate, i64)>, CoreError> {
    depreciation_for(cost, accumulated, rate_bp)?;
    let mut accumulated = accumulated;
    let mut projected = Vec::new();
    for end in months_due(in_service, depreciated_through, range.to) {
        let amount = depreciation_for(cost, accumulated, rate_bp)?;
        if amount == 0 {
            break;
        }
        accumulated = accumulated.checked_add(amount).ok_or(CoreError::Overflow)?;
        if end >= range.from {
            projected.push((end, amount));
        }
    }
    Ok(projected)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn default_rates_follow_lisr_34() {
        assert_eq!(AssetCategory::Computer.default_rate_bp(), 3000);
        assert_eq!(AssetCategory::Furniture.default_rate_bp(), 1000);
        assert_eq!(AssetCategory::Machinery.default_rate_bp(), 1000);
        assert_eq!(AssetCategory::Vehicle.default_rate_bp(), 2500);
        assert_eq!(AssetCategory::Other.default_rate_bp(), 1000);
    }

    #[test]
    fn default_rates_are_valid_monthly_rates() {
        for category in AssetCategory::ALL {
            assert!(monthly_amount(1_000_000, category.default_rate_bp()).is_ok());
        }
    }

    #[test]
    fn category_keys_round_trip_and_are_stable() {
        assert_eq!(AssetCategory::ALL.len(), 5);
        let keys: Vec<&str> = AssetCategory::ALL.iter().map(|c| c.key()).collect();
        assert_eq!(
            keys,
            ["computer", "furniture", "machinery", "vehicle", "other"]
        );
        let unique: HashSet<&str> = keys.iter().copied().collect();
        assert_eq!(unique.len(), keys.len());
        for category in AssetCategory::ALL {
            assert_eq!(AssetCategory::from_key(category.key()), Some(*category));
        }
        assert_eq!(AssetCategory::from_key("Computer"), None);
        assert_eq!(AssetCategory::from_key(""), None);
        assert_eq!(AssetCategory::from_key("truck"), None);
    }

    #[test]
    fn serde_form_equals_the_key() {
        for category in AssetCategory::ALL {
            let json = serde_json::to_string(category).unwrap();
            assert_eq!(json, format!("\"{}\"", category.key()));
            let back: AssetCategory = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *category);
        }
        assert!(serde_json::from_str::<AssetCategory>("\"Computer\"").is_err());
    }

    fn ensure_listed(category: AssetCategory) -> usize {
        match category {
            AssetCategory::Computer => 0,
            AssetCategory::Furniture => 1,
            AssetCategory::Machinery => 2,
            AssetCategory::Vehicle => 3,
            AssetCategory::Other => 4,
        }
    }

    #[test]
    fn all_lists_every_variant_in_declaration_order() {
        for (position, category) in AssetCategory::ALL.iter().enumerate() {
            assert_eq!(
                ensure_listed(*category),
                position,
                "{} is out of order",
                category.key()
            );
        }
        let probe = serde_json::from_str::<AssetCategory>("\"no_such_category\"").unwrap_err();
        let message = probe.to_string();
        let declared: HashSet<&str> = message
            .split_once("expected one of ")
            .expect("serde lists the declared variants")
            .1
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let listed: HashSet<&str> = AssetCategory::ALL.iter().map(|c| c.key()).collect();
        assert_eq!(declared, listed, "AssetCategory::ALL misses a variant");
    }

    #[test]
    fn monthly_amount_rounds_half_away() {
        assert_eq!(monthly_amount(1_000_000, 3000), Ok(25_000));
        assert_eq!(monthly_amount(100_001, 1000), Ok(833));
        assert_eq!(monthly_amount(10, 6000), Ok(1));
        assert_eq!(monthly_amount(9, 6000), Ok(0));
        assert_eq!(monthly_amount(18, 10_000), Ok(2));
        assert_eq!(monthly_amount(17, 10_000), Ok(1));
        assert_eq!(monthly_amount(0, 1000), Ok(0));
    }

    #[test]
    fn monthly_amount_handles_the_largest_cost() {
        assert_eq!(
            monthly_amount(i64::MAX, 10_000),
            Ok(768_614_336_404_564_651)
        );
        assert_eq!(monthly_amount(i64::MAX, 1), Ok(76_861_433_640_456));
    }

    #[test]
    fn monthly_amount_rejects_rates_outside_zero_exclusive_to_one_hundred_percent() {
        assert_eq!(
            monthly_amount(1_000, 0),
            Err(CoreError::InvalidDepreciationRate)
        );
        assert_eq!(
            monthly_amount(1_000, 10_001),
            Err(CoreError::InvalidDepreciationRate)
        );
        assert_eq!(
            monthly_amount(1_000, u32::MAX),
            Err(CoreError::InvalidDepreciationRate)
        );
        assert_eq!(monthly_amount(1_200_000, 10_000), Ok(100_000));
        assert_eq!(monthly_amount(1_200_000, 1), Ok(10));
    }

    #[test]
    fn monthly_amount_rejects_a_negative_cost() {
        assert_eq!(monthly_amount(-1, 1000), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn months_due_starts_the_month_after_service() {
        let in_service = date(2027, 1, 15);
        let through = date(2027, 4, 10);
        assert_eq!(
            months_due(in_service, None, through),
            [date(2027, 2, 28), date(2027, 3, 31)]
        );
        assert_eq!(
            months_due(in_service, Some(date(2027, 2, 28)), through),
            [date(2027, 3, 31)]
        );
    }

    #[test]
    fn months_due_includes_a_through_date_that_is_a_month_end() {
        assert_eq!(
            months_due(date(2027, 1, 15), None, date(2027, 4, 30)),
            [date(2027, 2, 28), date(2027, 3, 31), date(2027, 4, 30)]
        );
        assert_eq!(
            months_due(date(2027, 1, 15), None, date(2027, 4, 29)),
            [date(2027, 2, 28), date(2027, 3, 31)]
        );
    }

    #[test]
    fn months_due_is_empty_before_the_first_month_end() {
        assert!(months_due(date(2027, 1, 15), None, date(2027, 1, 31)).is_empty());
        assert!(months_due(date(2027, 1, 15), None, date(2027, 2, 27)).is_empty());
        assert!(months_due(date(2027, 1, 15), None, date(2026, 12, 31)).is_empty());
        assert_eq!(
            months_due(date(2027, 1, 31), None, date(2027, 2, 28)),
            [date(2027, 2, 28)]
        );
    }

    #[test]
    fn months_due_is_empty_when_everything_is_already_posted() {
        assert!(
            months_due(
                date(2027, 1, 15),
                Some(date(2027, 3, 31)),
                date(2027, 3, 31)
            )
            .is_empty()
        );
        assert!(
            months_due(
                date(2027, 1, 15),
                Some(date(2027, 6, 30)),
                date(2027, 3, 31)
            )
            .is_empty()
        );
    }

    #[test]
    fn months_due_ignores_a_depreciated_through_before_service() {
        assert_eq!(
            months_due(
                date(2027, 1, 15),
                Some(date(2020, 1, 31)),
                date(2027, 3, 31)
            ),
            [date(2027, 2, 28), date(2027, 3, 31)]
        );
    }

    #[test]
    fn months_due_handles_leap_februaries_and_year_ends() {
        assert_eq!(
            months_due(date(2027, 12, 31), None, date(2028, 3, 31)),
            [date(2028, 1, 31), date(2028, 2, 29), date(2028, 3, 31)]
        );
        assert_eq!(
            months_due(date(2099, 12, 1), None, date(2100, 3, 31)),
            [date(2100, 1, 31), date(2100, 2, 28), date(2100, 3, 31)]
        );
        assert_eq!(
            months_due(date(2027, 11, 3), None, date(2028, 1, 31)),
            [date(2027, 12, 31), date(2028, 1, 31)]
        );
        assert_eq!(
            months_due(date(2027, 1, 15), None, date(2027, 12, 31)).len(),
            11
        );
    }

    #[test]
    fn months_due_treats_a_mid_month_depreciated_through_as_not_covering_that_month() {
        assert_eq!(
            months_due(
                date(2027, 1, 15),
                Some(date(2027, 2, 10)),
                date(2027, 3, 31)
            ),
            [date(2027, 2, 28), date(2027, 3, 31)]
        );
    }

    #[test]
    fn months_due_does_not_run_past_the_end_of_the_calendar() {
        let due = months_due(date(262_142, 10, 15), None, NaiveDate::MAX);
        assert!(due.contains(&date(262_142, 11, 30)));
        assert!(due.iter().all(|d| *d <= NaiveDate::MAX));
    }

    #[test]
    fn last_month_takes_only_the_rest() {
        assert_eq!(depreciation_for(1000, 990, 3000), Ok(10));
        assert_eq!(depreciation_for(1000, 1000, 3000), Ok(0));
        assert_eq!(depreciation_for(1_000_000, 0, 3000), Ok(25_000));
        assert_eq!(depreciation_for(1_000_000, 975_000, 3000), Ok(25_000));
        assert_eq!(depreciation_for(1_000_000, 975_001, 3000), Ok(24_999));
    }

    #[test]
    fn depreciation_for_rejects_impossible_inputs() {
        assert_eq!(
            depreciation_for(1000, 1001, 3000),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            depreciation_for(1000, -1, 3000),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            depreciation_for(-1000, 0, 3000),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            depreciation_for(-1000, -2000, 3000),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            depreciation_for(1000, 0, 0),
            Err(CoreError::InvalidDepreciationRate)
        );
        assert_eq!(
            depreciation_for(1000, 0, 10_001),
            Err(CoreError::InvalidDepreciationRate)
        );
    }

    #[test]
    fn depreciation_for_is_never_negative_and_never_exceeds_the_rest() {
        for accumulated in [0, 1, 499, 500, 999, 1000] {
            let amount = depreciation_for(1000, accumulated, 6000).unwrap();
            assert!(amount >= 0);
            assert!(amount <= 1000 - accumulated);
        }
    }

    #[test]
    fn a_whole_life_of_months_adds_up_to_the_cost() {
        let cost = 1_000_001;
        let mut accumulated = 0;
        let mut months = 0;
        loop {
            let amount = depreciation_for(cost, accumulated, 3000).unwrap();
            if amount == 0 {
                break;
            }
            accumulated += amount;
            months += 1;
        }
        assert_eq!(accumulated, cost);
        assert_eq!(months, 41);
    }

    fn range(from: NaiveDate, to: NaiveDate) -> DateRange {
        DateRange { from, to }
    }

    #[test]
    fn projected_depreciation_inside_range() {
        let in_service = date(2027, 1, 10);
        let march_april = range(date(2027, 3, 1), date(2027, 4, 30));
        assert_eq!(
            projected_depreciation(2_000_000, 0, 3000, in_service, None, march_april),
            Ok(vec![
                (date(2027, 3, 31), 50_000),
                (date(2027, 4, 30), 50_000)
            ])
        );
        assert_eq!(
            projected_depreciation(
                2_000_000,
                100_000,
                3000,
                in_service,
                Some(date(2027, 3, 31)),
                march_april
            ),
            Ok(vec![(date(2027, 4, 30), 50_000)])
        );
    }

    #[test]
    fn projected_depreciation_last_month_takes_only_what_is_left() {
        let after_march = range(date(2027, 4, 1), date(2027, 8, 31));
        assert_eq!(
            projected_depreciation(
                100_000,
                99_000,
                3000,
                date(2027, 1, 10),
                Some(date(2027, 3, 31)),
                after_march
            ),
            Ok(vec![(date(2027, 4, 30), 1_000)])
        );
    }

    #[test]
    fn projected_depreciation_carries_the_months_before_the_range() {
        let range = range(date(2030, 5, 1), date(2030, 12, 31));
        assert_eq!(
            projected_depreciation(100_001, 0, 3000, date(2027, 1, 10), None, range),
            Ok(vec![(date(2030, 5, 31), 2_500), (date(2030, 6, 30), 1)])
        );
    }

    #[test]
    fn projected_depreciation_is_empty_when_nothing_falls_in_the_range() {
        let in_service = date(2027, 1, 10);
        assert_eq!(
            projected_depreciation(
                2_000_000,
                0,
                3000,
                in_service,
                None,
                range(date(2026, 1, 1), date(2026, 12, 31))
            ),
            Ok(vec![])
        );
        assert_eq!(
            projected_depreciation(
                2_000_000,
                0,
                3000,
                in_service,
                None,
                range(date(2027, 1, 1), date(2027, 1, 31))
            ),
            Ok(vec![])
        );
        assert_eq!(
            projected_depreciation(
                2_000_000,
                2_000_000,
                3000,
                in_service,
                Some(date(2030, 1, 31)),
                range(date(2031, 1, 1), date(2031, 12, 31))
            ),
            Ok(vec![])
        );
        assert_eq!(
            projected_depreciation(
                2_000_000,
                100_000,
                3000,
                in_service,
                Some(date(2027, 3, 31)),
                range(date(2027, 2, 1), date(2027, 3, 31))
            ),
            Ok(vec![])
        );
    }

    #[test]
    fn projected_depreciation_leaves_out_a_partial_last_month() {
        assert_eq!(
            projected_depreciation(
                2_000_000,
                0,
                3000,
                date(2027, 1, 10),
                None,
                range(date(2027, 3, 1), date(2027, 4, 29))
            ),
            Ok(vec![(date(2027, 3, 31), 50_000)])
        );
    }

    #[test]
    fn projected_depreciation_rejects_impossible_inputs() {
        let march = range(date(2027, 3, 1), date(2027, 3, 31));
        let in_service = date(2027, 1, 10);
        assert_eq!(
            projected_depreciation(1000, 1001, 3000, in_service, None, march),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            projected_depreciation(-1000, 0, 3000, in_service, None, march),
            Err(CoreError::InvalidAmount)
        );
        assert_eq!(
            projected_depreciation(1000, 0, 0, in_service, None, march),
            Err(CoreError::InvalidDepreciationRate)
        );
        assert_eq!(
            projected_depreciation(1000, 0, 10_001, in_service, None, march),
            Err(CoreError::InvalidDepreciationRate)
        );
    }
}
