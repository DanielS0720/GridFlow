use chrono::{Days, Months, NaiveDate};

use crate::CoreError;
use crate::depreciation::month_end;

/// An inclusive range of dates: both `from` and `to` belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DateRange {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl DateRange {
    /// A range from `from` to `to`, both included. `from > to` is [`CoreError::InvalidPeriod`].
    pub fn new(from: NaiveDate, to: NaiveDate) -> Result<DateRange, CoreError> {
        if from > to {
            return Err(CoreError::InvalidPeriod);
        }
        Ok(DateRange { from, to })
    }

    /// The number of days in the range, counting both ends (a single day is 1).
    pub fn days(&self) -> i64 {
        self.to.signed_duration_since(self.from).num_days() + 1
    }

    /// The calendar-month pieces of the range, in order. The first and the last piece are
    /// clipped to the range, so `2027-01-15..2027-03-10` gives January 15-31, all of February
    /// and March 1-10.
    pub fn months(&self) -> Vec<DateRange> {
        let mut pieces = Vec::new();
        let mut from = self.from;
        while from <= self.to {
            let to = month_end(from).map_or(self.to, |end| end.min(self.to));
            pieces.push(DateRange { from, to });
            match to.succ_opt() {
                Some(next) => from = next,
                None => break,
            }
        }
        pieces
    }
}

/// A reporting period, before it is turned into dates by a [`FiscalCalendar`].
///
/// A fiscal year is named by the calendar year it starts in, so with a fiscal year that starts
/// in April, `Year { year: 2027 }` runs from 2027-04-01 to 2028-03-31 and `Quarter { year: 2027,
/// quarter: 4 }` is January to March 2028. Months are always calendar months.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeriodSpec {
    Month { year: i32, month: u32 },
    Quarter { year: i32, quarter: u32 },
    Year { year: i32 },
    Custom(DateRange),
}

/// The month in which the business's fiscal year starts (1 = January, the calendar year).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FiscalCalendar {
    pub start_month: u32,
}

/// The first day of a month, or [`CoreError::InvalidPeriod`] if `year` or `month` is out of range.
fn first_of(year: i32, month: u32) -> Result<NaiveDate, CoreError> {
    NaiveDate::from_ymd_opt(year, month, 1).ok_or(CoreError::InvalidPeriod)
}

/// The last day of the `months` months that start on `from`.
fn last_day_after(from: NaiveDate, months: u32) -> Result<NaiveDate, CoreError> {
    from.checked_add_months(Months::new(months))
        .and_then(|next| next.pred_opt())
        .ok_or(CoreError::InvalidPeriod)
}

impl FiscalCalendar {
    /// A calendar whose fiscal year starts in `start_month`. Outside 1..=12 is
    /// [`CoreError::InvalidPeriod`].
    pub fn new(start_month: u32) -> Result<FiscalCalendar, CoreError> {
        let calendar = FiscalCalendar { start_month };
        calendar.check()?;
        Ok(calendar)
    }

    fn check(&self) -> Result<(), CoreError> {
        if (1..=12).contains(&self.start_month) {
            Ok(())
        } else {
            Err(CoreError::InvalidPeriod)
        }
    }

    /// The dates that `spec` covers.
    ///
    /// A month outside 1..=12, a quarter outside 1..=4, a `start_month` outside 1..=12, a custom
    /// range with `from > to` or a year the calendar cannot represent is
    /// [`CoreError::InvalidPeriod`].
    pub fn resolve(&self, spec: &PeriodSpec) -> Result<DateRange, CoreError> {
        self.check()?;
        match *spec {
            PeriodSpec::Month { year, month } => {
                if !(1..=12).contains(&month) {
                    return Err(CoreError::InvalidPeriod);
                }
                let from = first_of(year, month)?;
                Ok(DateRange {
                    from,
                    to: last_day_after(from, 1)?,
                })
            }
            PeriodSpec::Quarter { year, quarter } => {
                if !(1..=4).contains(&quarter) {
                    return Err(CoreError::InvalidPeriod);
                }
                let from = first_of(year, self.start_month)?
                    .checked_add_months(Months::new(3 * (quarter - 1)))
                    .ok_or(CoreError::InvalidPeriod)?;
                Ok(DateRange {
                    from,
                    to: last_day_after(from, 3)?,
                })
            }
            PeriodSpec::Year { year } => {
                let from = first_of(year, self.start_month)?;
                Ok(DateRange {
                    from,
                    to: last_day_after(from, 12)?,
                })
            }
            PeriodSpec::Custom(range) => DateRange::new(range.from, range.to),
        }
    }

    /// The period right before `spec`: the month before, the quarter before (the last quarter of
    /// the previous fiscal year for a first quarter), the year before, or, for a custom range,
    /// the range of the same number of days that ends the day before it starts.
    ///
    /// It assumes a valid `spec`; call [`FiscalCalendar::resolve`] to validate it.
    pub fn previous(&self, spec: &PeriodSpec) -> PeriodSpec {
        match *spec {
            PeriodSpec::Month { year, month } if month <= 1 => PeriodSpec::Month {
                year: year.saturating_sub(1),
                month: 12,
            },
            PeriodSpec::Month { year, month } => PeriodSpec::Month {
                year,
                month: month - 1,
            },
            PeriodSpec::Quarter { year, quarter } if quarter <= 1 => PeriodSpec::Quarter {
                year: year.saturating_sub(1),
                quarter: 4,
            },
            PeriodSpec::Quarter { year, quarter } => PeriodSpec::Quarter {
                year,
                quarter: quarter - 1,
            },
            PeriodSpec::Year { year } => PeriodSpec::Year {
                year: year.saturating_sub(1),
            },
            PeriodSpec::Custom(range) => {
                let to = range.from.pred_opt().unwrap_or(NaiveDate::MIN);
                let extra_days = u64::try_from(range.days().max(1) - 1).unwrap_or(0);
                let from = to
                    .checked_sub_days(Days::new(extra_days))
                    .unwrap_or(NaiveDate::MIN);
                PeriodSpec::Custom(DateRange { from, to })
            }
        }
    }

    /// The same period one year earlier. A custom range moves both ends back 12 months, and 29
    /// February becomes 28 February.
    ///
    /// It assumes a valid `spec`; call [`FiscalCalendar::resolve`] to validate it.
    pub fn same_period_last_year(&self, spec: &PeriodSpec) -> PeriodSpec {
        let year_before = |date: NaiveDate| {
            date.checked_sub_months(Months::new(12))
                .unwrap_or(NaiveDate::MIN)
        };
        match *spec {
            PeriodSpec::Month { year, month } => PeriodSpec::Month {
                year: year.saturating_sub(1),
                month,
            },
            PeriodSpec::Quarter { year, quarter } => PeriodSpec::Quarter {
                year: year.saturating_sub(1),
                quarter,
            },
            PeriodSpec::Year { year } => PeriodSpec::Year {
                year: year.saturating_sub(1),
            },
            PeriodSpec::Custom(range) => PeriodSpec::Custom(DateRange {
                from: year_before(range.from),
                to: year_before(range.to),
            }),
        }
    }
}

/// The direction of a change between two amounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trend {
    Up,
    Down,
    Flat,
}

/// `numerator / denominator` rounded half away from zero. `denominator` must be positive.
fn divide_half_away(numerator: i128, denominator: i128) -> i128 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    if remainder.abs() * 2 >= denominator {
        quotient + numerator.signum()
    } else {
        quotient
    }
}

/// `amount * 10 000 / divisor` in basis points, rounded half away from zero, or `None` if the
/// result does not fit in an `i64`.
fn ratio_bp(amount: i128, divisor: i128) -> Option<i64> {
    i64::try_from(divide_half_away(amount * 10_000, divisor)).ok()
}

/// The change from `previous` to `current` in basis points of `|previous|`
/// (`2500` = +25.00 %), rounded half away from zero.
///
/// It is `None` when `previous` is 0 (there is no base to compare with) and when the result
/// does not fit in an `i64`. Dividing by `|previous|` keeps the sign meaningful for negative
/// bases: going from -100 to -50 is +50.00 %.
pub fn change_bp(current: i64, previous: i64) -> Option<i64> {
    if previous == 0 {
        return None;
    }
    let difference = i128::from(current) - i128::from(previous);
    ratio_bp(difference, i128::from(previous).abs())
}

/// Whether `current` is above, below or equal to `previous`. The raw amounts are compared, so
/// -50 against -100 is [`Trend::Up`] and any amount against 0 has a direction.
pub fn trend(current: i64, previous: i64) -> Trend {
    match current.cmp(&previous) {
        std::cmp::Ordering::Greater => Trend::Up,
        std::cmp::Ordering::Less => Trend::Down,
        std::cmp::Ordering::Equal => Trend::Flat,
    }
}

/// `amount` as a share of `revenue` in basis points (`2500` = 25.00 %), rounded half away from
/// zero.
///
/// It is `None` when `revenue <= 0` (a margin over no or negative revenue says nothing) and when
/// the result does not fit in an `i64`.
pub fn margin_bp(amount: i64, revenue: i64) -> Option<i64> {
    if revenue <= 0 {
        return None;
    }
    ratio_bp(i128::from(amount), i128::from(revenue))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn range(from: NaiveDate, to: NaiveDate) -> DateRange {
        DateRange { from, to }
    }

    fn calendar(start_month: u32) -> FiscalCalendar {
        FiscalCalendar { start_month }
    }

    #[test]
    fn calendar_year_quarters() {
        let cal = calendar(1);
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 1
            }),
            Ok(range(date(2027, 1, 1), date(2027, 3, 31)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 4
            }),
            Ok(range(date(2027, 10, 1), date(2027, 12, 31)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Year { year: 2027 }),
            Ok(range(date(2027, 1, 1), date(2027, 12, 31)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Month {
                year: 2028,
                month: 2
            }),
            Ok(range(date(2028, 2, 1), date(2028, 2, 29)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Month {
                year: 2027,
                month: 12
            }),
            Ok(range(date(2027, 12, 1), date(2027, 12, 31)))
        );
    }

    #[test]
    fn fiscal_year_starting_april() {
        let cal = calendar(4);
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 1
            }),
            Ok(range(date(2027, 4, 1), date(2027, 6, 30)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 4
            }),
            Ok(range(date(2028, 1, 1), date(2028, 3, 31)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Year { year: 2027 }),
            Ok(range(date(2027, 4, 1), date(2028, 3, 31)))
        );
        assert_eq!(
            calendar(12).resolve(&PeriodSpec::Year { year: 2027 }),
            Ok(range(date(2027, 12, 1), date(2028, 11, 30)))
        );
    }

    #[test]
    fn months_are_calendar_months_whatever_the_fiscal_year() {
        assert_eq!(
            calendar(4).resolve(&PeriodSpec::Month {
                year: 2027,
                month: 2
            }),
            Ok(range(date(2027, 2, 1), date(2027, 2, 28)))
        );
    }

    #[test]
    fn custom_ranges_resolve_to_themselves() {
        let custom = range(date(2026, 11, 15), date(2027, 2, 3));
        assert_eq!(calendar(4).resolve(&PeriodSpec::Custom(custom)), Ok(custom));
    }

    #[test]
    fn previous_periods() {
        let cal = calendar(1);
        assert_eq!(
            cal.previous(&PeriodSpec::Month {
                year: 2027,
                month: 1
            }),
            PeriodSpec::Month {
                year: 2026,
                month: 12
            }
        );
        assert_eq!(
            cal.previous(&PeriodSpec::Month {
                year: 2027,
                month: 3
            }),
            PeriodSpec::Month {
                year: 2027,
                month: 2
            }
        );
        assert_eq!(
            cal.previous(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 1
            }),
            PeriodSpec::Quarter {
                year: 2026,
                quarter: 4
            }
        );
        assert_eq!(
            cal.previous(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 3
            }),
            PeriodSpec::Quarter {
                year: 2027,
                quarter: 2
            }
        );
        assert_eq!(
            cal.previous(&PeriodSpec::Year { year: 2027 }),
            PeriodSpec::Year { year: 2026 }
        );
        assert_eq!(
            cal.previous(&PeriodSpec::Custom(range(
                date(2027, 3, 10),
                date(2027, 3, 19)
            ))),
            PeriodSpec::Custom(range(date(2027, 2, 28), date(2027, 3, 9)))
        );
    }

    #[test]
    fn fiscal_year_starting_december_crosses_the_calendar_year() {
        let cal = calendar(12);
        let quarter = |quarter| PeriodSpec::Quarter {
            year: 2027,
            quarter,
        };
        assert_eq!(
            cal.resolve(&quarter(1)),
            Ok(range(date(2027, 12, 1), date(2028, 2, 29)))
        );
        assert_eq!(
            cal.resolve(&quarter(2)),
            Ok(range(date(2028, 3, 1), date(2028, 5, 31)))
        );
        assert_eq!(
            cal.resolve(&quarter(4)),
            Ok(range(date(2028, 9, 1), date(2028, 11, 30)))
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Year { year: 2027 }),
            Ok(range(date(2027, 12, 1), date(2028, 11, 30)))
        );
        assert_eq!(
            cal.resolve(&cal.previous(&quarter(1))),
            Ok(range(date(2027, 9, 1), date(2027, 11, 30)))
        );
        assert_eq!(
            cal.resolve(&cal.same_period_last_year(&quarter(1))),
            Ok(range(date(2026, 12, 1), date(2027, 2, 28)))
        );
    }

    #[test]
    fn previous_fiscal_quarter_crosses_into_the_previous_fiscal_year() {
        let cal = calendar(4);
        let previous = cal.previous(&PeriodSpec::Quarter {
            year: 2027,
            quarter: 1,
        });
        assert_eq!(
            cal.resolve(&previous),
            Ok(range(date(2027, 1, 1), date(2027, 3, 31)))
        );
    }

    #[test]
    fn previous_custom_range_has_the_same_number_of_days() {
        let current = range(date(2028, 1, 1), date(2028, 12, 31));
        let PeriodSpec::Custom(previous) = calendar(1).previous(&PeriodSpec::Custom(current))
        else {
            panic!("a custom range stays custom");
        };
        assert_eq!(previous.days(), current.days());
        assert_eq!(previous.to, date(2027, 12, 31));
        assert_eq!(previous.from, date(2026, 12, 31));
    }

    #[test]
    fn same_period_last_year_clamps_feb_29() {
        let cal = calendar(1);
        assert_eq!(
            cal.same_period_last_year(&PeriodSpec::Custom(range(
                date(2028, 2, 29),
                date(2028, 3, 1)
            ))),
            PeriodSpec::Custom(range(date(2027, 2, 28), date(2027, 3, 1)))
        );
        assert_eq!(
            cal.same_period_last_year(&PeriodSpec::Month {
                year: 2028,
                month: 2
            }),
            PeriodSpec::Month {
                year: 2027,
                month: 2
            }
        );
        assert_eq!(
            cal.same_period_last_year(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 2
            }),
            PeriodSpec::Quarter {
                year: 2026,
                quarter: 2
            }
        );
        assert_eq!(
            cal.same_period_last_year(&PeriodSpec::Year { year: 2027 }),
            PeriodSpec::Year { year: 2026 }
        );
    }

    #[test]
    fn same_period_last_year_of_a_range_across_years() {
        assert_eq!(
            calendar(1).same_period_last_year(&PeriodSpec::Custom(range(
                date(2027, 11, 15),
                date(2028, 2, 3)
            ))),
            PeriodSpec::Custom(range(date(2026, 11, 15), date(2027, 2, 3)))
        );
    }

    #[test]
    fn invalid_specs() {
        let cal = calendar(1);
        assert_eq!(
            cal.resolve(&PeriodSpec::Month {
                year: 2027,
                month: 13
            }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Month {
                year: 2027,
                month: 0
            }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 5
            }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Quarter {
                year: 2027,
                quarter: 0
            }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            calendar(0).resolve(&PeriodSpec::Year { year: 2027 }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            calendar(13).resolve(&PeriodSpec::Year { year: 2027 }),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(FiscalCalendar::new(0), Err(CoreError::InvalidPeriod));
        assert_eq!(FiscalCalendar::new(13), Err(CoreError::InvalidPeriod));
        assert_eq!(FiscalCalendar::new(4), Ok(calendar(4)));
        assert_eq!(
            DateRange::new(date(2027, 3, 2), date(2027, 3, 1)),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Custom(range(
                date(2027, 3, 2),
                date(2027, 3, 1)
            ))),
            Err(CoreError::InvalidPeriod)
        );
        assert_eq!(
            cal.resolve(&PeriodSpec::Year { year: i32::MAX }),
            Err(CoreError::InvalidPeriod)
        );
    }

    #[test]
    fn date_range_is_inclusive_on_both_ends() {
        assert_eq!(
            DateRange::new(date(2027, 3, 1), date(2027, 3, 1)).map(|r| r.days()),
            Ok(1)
        );
        assert_eq!(range(date(2027, 3, 1), date(2027, 3, 31)).days(), 31);
        assert_eq!(range(date(2028, 1, 1), date(2028, 12, 31)).days(), 366);
        assert_eq!(range(date(2027, 1, 1), date(2027, 12, 31)).days(), 365);
    }

    #[test]
    fn months_split_a_range_into_clipped_calendar_months() {
        assert_eq!(
            range(date(2027, 1, 15), date(2027, 3, 10)).months(),
            [
                range(date(2027, 1, 15), date(2027, 1, 31)),
                range(date(2027, 2, 1), date(2027, 2, 28)),
                range(date(2027, 3, 1), date(2027, 3, 10)),
            ]
        );
        assert_eq!(
            range(date(2027, 3, 1), date(2027, 3, 31)).months(),
            [range(date(2027, 3, 1), date(2027, 3, 31))]
        );
        assert_eq!(
            range(date(2027, 3, 5), date(2027, 3, 5)).months(),
            [range(date(2027, 3, 5), date(2027, 3, 5))]
        );
        assert_eq!(
            range(date(2027, 12, 20), date(2028, 2, 29)).months(),
            [
                range(date(2027, 12, 20), date(2027, 12, 31)),
                range(date(2028, 1, 1), date(2028, 1, 31)),
                range(date(2028, 2, 1), date(2028, 2, 29)),
            ]
        );
    }

    #[test]
    fn months_cover_a_whole_year_without_gaps_or_overlaps() {
        let year = range(date(2027, 1, 1), date(2027, 12, 31));
        let pieces = year.months();
        assert_eq!(pieces.len(), 12);
        assert_eq!(pieces.iter().map(DateRange::days).sum::<i64>(), year.days());
        for pair in pieces.windows(2) {
            assert_eq!(pair[0].to.succ_opt(), Some(pair[1].from));
        }
    }

    #[test]
    fn months_stop_at_the_end_of_the_calendar() {
        let pieces = range(date(262_142, 11, 15), NaiveDate::MAX).months();
        assert_eq!(pieces.last().map(|p| p.to), Some(NaiveDate::MAX));
        assert_eq!(pieces.len(), 2);
    }

    #[test]
    fn change_and_margin() {
        assert_eq!(change_bp(1000, 800), Some(2500));
        assert_eq!(change_bp(800, 1000), Some(-2000));
        assert_eq!(change_bp(-50, -100), Some(5000));
        assert_eq!(change_bp(-100, -50), Some(-10_000));
        assert_eq!(change_bp(5, 0), None);
        assert_eq!(change_bp(0, 0), None);
        assert_eq!(change_bp(0, 800), Some(-10_000));
        assert_eq!(margin_bp(250, 1000), Some(2500));
        assert_eq!(margin_bp(1, 3), Some(3333));
        assert_eq!(margin_bp(2, 3), Some(6667));
        assert_eq!(margin_bp(5, 0), None);
        assert_eq!(margin_bp(5, -10), None);
        assert_eq!(margin_bp(-250, 1000), Some(-2500));
        assert_eq!(margin_bp(0, 1000), Some(0));
        assert_eq!(trend(5, 5), Trend::Flat);
    }

    #[test]
    fn change_and_margin_round_half_away_from_zero() {
        assert_eq!(change_bp(20_001, 20_000), Some(1));
        assert_eq!(change_bp(19_999, 20_000), Some(-1));
        assert_eq!(change_bp(-19_999, -20_000), Some(1));
        assert_eq!(change_bp(-20_001, -20_000), Some(-1));
        assert_eq!(change_bp(1, 3), Some(-6667));
        assert_eq!(margin_bp(1, 20_000), Some(1));
        assert_eq!(margin_bp(-1, 20_000), Some(-1));
        assert_eq!(margin_bp(-1, 3), Some(-3333));
        assert_eq!(margin_bp(-2, 3), Some(-6667));
    }

    #[test]
    fn change_and_margin_survive_the_largest_amounts() {
        assert_eq!(change_bp(i64::MAX, i64::MAX), Some(0));
        assert_eq!(change_bp(i64::MAX, i64::MIN), Some(20_000));
        assert_eq!(change_bp(i64::MIN, i64::MAX), Some(-20_000));
        assert_eq!(change_bp(i64::MIN, i64::MIN), Some(0));
        assert_eq!(change_bp(i64::MAX, 1), None);
        assert_eq!(change_bp(i64::MIN, 1), None);
        assert_eq!(margin_bp(i64::MAX, i64::MAX), Some(10_000));
        assert_eq!(margin_bp(i64::MIN, i64::MAX), Some(-10_000));
        assert_eq!(margin_bp(i64::MAX, 1), None);
    }

    #[test]
    fn trend_compares_the_raw_amounts() {
        assert_eq!(trend(1000, 800), Trend::Up);
        assert_eq!(trend(800, 1000), Trend::Down);
        assert_eq!(trend(5, 5), Trend::Flat);
        assert_eq!(trend(-50, -100), Trend::Up);
        assert_eq!(trend(-100, -50), Trend::Down);
        assert_eq!(trend(5, 0), Trend::Up);
        assert_eq!(trend(-5, 0), Trend::Down);
        assert_eq!(trend(0, 0), Trend::Flat);
    }
}
