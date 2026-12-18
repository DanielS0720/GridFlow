//! The query every report takes (`period`, `year`, `month`, `quarter`, `from`, `to`, `compare`,
//! `lang`, `as_of`) and what it resolves to.

use chrono::{Datelike, Months, NaiveDate};
use gridflow_core::{DateRange, FiscalCalendar, PeriodSpec};
use gridflow_store::BusinessSettings;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use super::i18n::Lang;
use crate::error::ApiError;

/// The longest custom range: five years, so a report never walks an unbounded number of months.
const MAX_CUSTOM_MONTHS: u32 = 60;

/// The years a report can name.
const YEARS: std::ops::RangeInclusive<i32> = 1..=9999;

/// The kind of reporting period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeriodKind {
    Month,
    Quarter,
    Year,
    Custom,
}

/// Which comparatives a report carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    None,
    Previous,
    LastYear,
    #[default]
    Both,
}

impl Compare {
    /// Whether the previous period is wanted.
    pub fn previous(self) -> bool {
        matches!(self, Compare::Previous | Compare::Both)
    }

    /// Whether the same period of the year before is wanted.
    pub fn last_year(self) -> bool {
        matches!(self, Compare::LastYear | Compare::Both)
    }
}

/// Whether a report covers a span of time (flows such as the income statement) or a point in
/// time (balances such as the inventory).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    Flow,
    PointInTime,
}

/// The report query, as sent.
///
/// Each period kind takes exactly its own fields: `month` takes `year` and `month`; `quarter`
/// takes `year` and `quarter` (fiscal quarters: with a fiscal year that starts in April,
/// `quarter=1` is April to June); `year` takes `year` (the fiscal year that starts in that
/// calendar year); `custom` takes `from` and `to` (both included, at most five years).
#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ReportQuery {
    /// `month`, `quarter`, `year` or `custom`.
    #[param(value_type = Option<String>, example = "month")]
    pub period: Option<PeriodKind>,
    /// The calendar year of a month, or the year a fiscal quarter or fiscal year starts in,
    /// 1 to 9999.
    #[param(example = 2027)]
    pub year: Option<i32>,
    /// The month, 1 to 12, for `period=month`.
    #[param(example = 3)]
    pub month: Option<u32>,
    /// The fiscal quarter, 1 to 4, for `period=quarter`.
    pub quarter: Option<u32>,
    /// The first day of a `custom` period.
    pub from: Option<NaiveDate>,
    /// The last day of a `custom` period, included; at most five years after `from`.
    pub to: Option<NaiveDate>,
    /// `none`, `previous`, `last_year` or `both` (the default).
    #[param(value_type = Option<String>, example = "both")]
    pub compare: Option<Compare>,
    /// `es` or `en`. Defaults to the settings' `report_language`.
    #[param(value_type = Option<String>, example = "es")]
    pub lang: Option<Lang>,
    /// Only for point-in-time reports: the date the balances are read at. Refused by the income
    /// statement and the other flow reports.
    pub as_of: Option<NaiveDate>,
}

/// A report query checked against the settings and today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedQuery {
    pub spec: PeriodSpec,
    pub range: DateRange,
    pub compare: Compare,
    pub lang: Lang,
    /// The date point-in-time values are read at. For a flow report it is `range.to` cut at
    /// today; for a point-in-time report see [`ReportQuery::resolve`].
    pub as_of: NaiveDate,
}

fn invalid<T>(message: &str) -> Result<T, ApiError> {
    Err(ApiError::Validation(message.to_owned()))
}

fn required<T>(value: Option<T>, message: &str) -> Result<T, ApiError> {
    match value {
        Some(value) => Ok(value),
        None => invalid(message),
    }
}

fn year(value: Option<i32>, period: &str) -> Result<i32, ApiError> {
    let year = required(value, &format!("period={period} requires year"))?;
    if !YEARS.contains(&year) {
        return invalid("year must be between 1 and 9999");
    }
    Ok(year)
}

/// The fiscal calendar of the settings. A stored start month outside 1..=12 (a hand-edited row)
/// is a server fault, not the client's.
pub fn calendar(settings: &BusinessSettings) -> Result<FiscalCalendar, ApiError> {
    FiscalCalendar::new(settings.fiscal_year_start_month).map_err(|_| {
        ApiError::Backend(format!(
            "the stored fiscal_year_start_month {} is not a month",
            settings.fiscal_year_start_month
        ))
    })
}

/// The dates of `spec`, a `422` when they cannot be represented.
pub fn resolve_spec(calendar: &FiscalCalendar, spec: &PeriodSpec) -> Result<DateRange, ApiError> {
    calendar
        .resolve(spec)
        .map_err(|_| ApiError::Validation("the period is not a valid period".to_owned()))
}

impl ReportQuery {
    /// Which fields this query has that `kind` does not take.
    fn extra_fields(&self, kind: PeriodKind) -> Vec<&'static str> {
        let allowed: &[&str] = match kind {
            PeriodKind::Month => &["year", "month"],
            PeriodKind::Quarter => &["year", "quarter"],
            PeriodKind::Year => &["year"],
            PeriodKind::Custom => &["from", "to"],
        };
        let present = [
            ("year", self.year.is_some()),
            ("month", self.month.is_some()),
            ("quarter", self.quarter.is_some()),
            ("from", self.from.is_some()),
            ("to", self.to.is_some()),
        ];
        present
            .into_iter()
            .filter(|(name, is_present)| *is_present && !allowed.contains(name))
            .map(|(name, _)| name)
            .collect()
    }

    /// The period the query names, checked: every field its kind requires, none it does not,
    /// `from <= to` and a custom range of at most five years. Without `period`, `None`.
    fn spec(&self) -> Result<Option<PeriodSpec>, ApiError> {
        let Some(kind) = self.period else {
            let any = self.year.is_some()
                || self.month.is_some()
                || self.quarter.is_some()
                || self.from.is_some()
                || self.to.is_some();
            if any {
                return invalid("year, month, quarter, from and to need a period");
            }
            return Ok(None);
        };
        let extra = self.extra_fields(kind);
        if !extra.is_empty() {
            return invalid(&format!("this period does not take {}", extra.join(" or ")));
        }
        let spec = match kind {
            PeriodKind::Month => {
                let year = year(self.year, "month")?;
                let month = required(self.month, "period=month requires month")?;
                if !(1..=12).contains(&month) {
                    return invalid("month must be between 1 and 12");
                }
                PeriodSpec::Month { year, month }
            }
            PeriodKind::Quarter => {
                let year = year(self.year, "quarter")?;
                let quarter = required(self.quarter, "period=quarter requires quarter")?;
                if !(1..=4).contains(&quarter) {
                    return invalid("quarter must be between 1 and 4");
                }
                PeriodSpec::Quarter { year, quarter }
            }
            PeriodKind::Year => PeriodSpec::Year {
                year: year(self.year, "year")?,
            },
            PeriodKind::Custom => {
                let from = required(self.from, "period=custom requires from")?;
                let to = required(self.to, "period=custom requires to")?;
                if from > to {
                    return invalid("from must not be after to");
                }
                for date in [from, to] {
                    if !YEARS.contains(&date.year()) {
                        return invalid("dates must be in the years 1 to 9999");
                    }
                }
                let limit = from.checked_add_months(Months::new(MAX_CUSTOM_MONTHS));
                if limit.is_none_or(|limit| to >= limit) {
                    return invalid("a custom period can be at most five years long");
                }
                PeriodSpec::Custom(DateRange { from, to })
            }
        };
        Ok(Some(spec))
    }

    /// Checks the query and resolves it with the fiscal calendar and report language of
    /// `settings` and today's date. Every problem is a `422 validation_error`.
    ///
    /// - [`ReportKind::Flow`] (the income statement and the other reports over a span of time):
    ///   `period` is required and `as_of` is refused. `as_of` resolves to `range.to`, or today
    ///   when the period ends after today.
    /// - [`ReportKind::PointInTime`] (inventory, receivables, payables, money accounts, fixed
    ///   assets): `period` is optional. `as_of` defaults to the period's end cut at today, or to
    ///   today without a period; an explicit `as_of` is taken as sent. Without a period the
    ///   range is the calendar month of `as_of`.
    ///
    /// `compare` defaults to `both` and `lang` to the settings' `report_language` (Spanish if
    /// that is somehow not a known code).
    pub fn resolve(
        &self,
        settings: &BusinessSettings,
        today: NaiveDate,
        kind: ReportKind,
    ) -> Result<ResolvedQuery, ApiError> {
        let calendar = calendar(settings)?;
        let compare = self.compare.unwrap_or_default();
        let lang = self
            .lang
            .or_else(|| Lang::from_key(&settings.report_language))
            .unwrap_or(Lang::Es);
        let spec = self.spec()?;
        if kind == ReportKind::Flow && self.as_of.is_some() {
            return invalid("as_of is only for point-in-time reports");
        }
        let (spec, as_of) = match (spec, kind) {
            (None, ReportKind::Flow) => return invalid("period is required"),
            (Some(spec), ReportKind::Flow) => {
                let range = resolve_spec(&calendar, &spec)?;
                (spec, range.to.min(today))
            }
            (Some(spec), ReportKind::PointInTime) => {
                let range = resolve_spec(&calendar, &spec)?;
                (spec, self.as_of.unwrap_or(range.to.min(today)))
            }
            (None, ReportKind::PointInTime) => {
                let as_of = self.as_of.unwrap_or(today);
                let spec = PeriodSpec::Month {
                    year: as_of.year(),
                    month: as_of.month(),
                };
                (spec, as_of)
            }
        };
        let range = resolve_spec(&calendar, &spec)?;
        Ok(ResolvedQuery {
            spec,
            range,
            compare,
            lang,
            as_of,
        })
    }
}

#[cfg(test)]
mod tests {
    use gridflow_core::Currency;

    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn settings(start_month: u32, language: &str) -> BusinessSettings {
        let mut settings =
            BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap());
        settings.fiscal_year_start_month = start_month;
        settings.report_language = language.to_owned();
        settings
    }

    fn parse(query: &str) -> ReportQuery {
        let uri: axum::http::Uri = format!("/?{query}").parse().unwrap();
        axum::extract::Query::<ReportQuery>::try_from_uri(&uri)
            .unwrap()
            .0
    }

    fn flow(query: &str) -> Result<ResolvedQuery, ApiError> {
        parse(query).resolve(&settings(1, "es"), day(2027, 4, 15), ReportKind::Flow)
    }

    fn point(query: &str) -> Result<ResolvedQuery, ApiError> {
        parse(query).resolve(
            &settings(1, "es"),
            day(2027, 4, 15),
            ReportKind::PointInTime,
        )
    }

    #[test]
    fn a_month_resolves_with_the_defaults() {
        let resolved = flow("period=month&year=2027&month=3").unwrap();
        assert_eq!(
            resolved,
            ResolvedQuery {
                spec: PeriodSpec::Month {
                    year: 2027,
                    month: 3
                },
                range: DateRange::new(day(2027, 3, 1), day(2027, 3, 31)).unwrap(),
                compare: Compare::Both,
                lang: Lang::Es,
                as_of: day(2027, 3, 31),
            }
        );
    }

    #[test]
    fn a_flow_period_after_today_is_cut_at_today_for_as_of_only() {
        let resolved = flow("period=month&year=2027&month=4").unwrap();
        assert_eq!(resolved.range.to, day(2027, 4, 30));
        assert_eq!(resolved.as_of, day(2027, 4, 15));
    }

    #[test]
    fn language_and_compare() {
        let english = parse("period=year&year=2027")
            .resolve(&settings(1, "en"), day(2027, 4, 15), ReportKind::Flow)
            .unwrap();
        assert_eq!(english.lang, Lang::En);
        let spanish = parse("period=year&year=2027&lang=es&compare=last_year")
            .resolve(&settings(1, "en"), day(2027, 4, 15), ReportKind::Flow)
            .unwrap();
        assert_eq!(spanish.lang, Lang::Es);
        assert_eq!(spanish.compare, Compare::LastYear);
        assert!(!spanish.compare.previous() && spanish.compare.last_year());
        assert!(Compare::Both.previous() && Compare::Both.last_year());
        assert!(!Compare::None.previous() && !Compare::None.last_year());
    }

    #[test]
    fn fiscal_quarters_use_the_settings() {
        let resolved = parse("period=quarter&year=2027&quarter=1")
            .resolve(&settings(4, "es"), day(2027, 4, 15), ReportKind::Flow)
            .unwrap();
        assert_eq!(
            resolved.range,
            DateRange::new(day(2027, 4, 1), day(2027, 6, 30)).unwrap()
        );
    }

    #[test]
    fn custom_ranges_are_capped_at_five_years() {
        assert!(flow("period=custom&from=2020-01-01&to=2024-12-31").is_ok());
        assert!(flow("period=custom&from=2024-02-29&to=2029-02-27").is_ok());
        for query in [
            "period=custom&from=2020-01-01&to=2025-01-01",
            "period=custom&from=2024-02-29&to=2029-02-28",
            "period=custom&from=2027-03-02&to=2027-03-01",
        ] {
            assert!(
                matches!(flow(query), Err(ApiError::Validation(_))),
                "{query}"
            );
        }
    }

    #[test]
    fn missing_and_extra_fields_are_refused() {
        for query in [
            "",
            "period=month&month=3",
            "period=month&year=2027",
            "period=month&year=2027&month=0",
            "period=month&year=2027&month=3&quarter=1",
            "period=month&year=2027&month=3&from=2027-03-01",
            "period=quarter&year=2027&quarter=5",
            "period=quarter&year=2027&quarter=0",
            "period=quarter&quarter=1",
            "period=year",
            "period=year&year=2027&month=1",
            "period=year&year=0",
            "period=year&year=10000",
            "period=custom&from=2027-01-01",
            "period=custom&to=2027-01-01",
            "period=custom&from=2027-01-01&to=2027-01-02&year=2027",
            "period=month&year=2027&month=3&as_of=2027-03-31",
        ] {
            assert!(
                matches!(flow(query), Err(ApiError::Validation(_))),
                "{query}"
            );
        }
    }

    #[test]
    fn point_in_time_reports_default_as_of() {
        let without_period = point("").unwrap();
        assert_eq!(without_period.as_of, day(2027, 4, 15));
        assert_eq!(
            without_period.range,
            DateRange::new(day(2027, 4, 1), day(2027, 4, 30)).unwrap()
        );
        let past = point("period=month&year=2027&month=2").unwrap();
        assert_eq!(past.as_of, day(2027, 2, 28));
        let current = point("period=quarter&year=2027&quarter=2").unwrap();
        assert_eq!(current.as_of, day(2027, 4, 15));
        let explicit = point("as_of=2026-12-31").unwrap();
        assert_eq!(explicit.as_of, day(2026, 12, 31));
        assert_eq!(explicit.range.from, day(2026, 12, 1));
        assert!(matches!(point("year=2027"), Err(ApiError::Validation(_))));
        assert!(matches!(
            point("from=2027-01-01"),
            Err(ApiError::Validation(_))
        ));
    }

    #[test]
    fn a_bad_stored_fiscal_month_is_a_server_fault() {
        let result = parse("period=year&year=2027").resolve(
            &settings(13, "es"),
            day(2027, 4, 15),
            ReportKind::Flow,
        );
        assert!(matches!(result, Err(ApiError::Backend(_))));
    }
}
