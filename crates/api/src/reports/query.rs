//! The query every report takes (`period`, `year`, `month`, `quarter`, `from`, `to`, `compare`,
//! `lang`, `as_of`) and what it resolves to.

use std::ops::RangeInclusive;

use chrono::{Datelike, Months, NaiveDate};
use gridflow_core::sankey::LayoutOptions;
use gridflow_core::{DateRange, FiscalCalendar, PeriodSpec};
use gridflow_store::BusinessSettings;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::i18n::Lang;
use super::png;
use crate::error::ApiError;

/// The longest custom range: five years, so a report never walks an unbounded number of months.
const MAX_CUSTOM_MONTHS: u32 = 60;

/// The years a report can name.
const YEARS: std::ops::RangeInclusive<i32> = 1..=9999;

/// The kind of reporting period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeriodKind {
    Month,
    Quarter,
    Year,
    Custom,
}

/// Which comparatives a report carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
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
#[derive(Debug, Clone, Default, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ReportQuery {
    /// `month`, `quarter`, `year` or `custom`.
    #[param(value_type = Option<String>, example = "month")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<PeriodKind>,
    /// The calendar year of a month, or the year a fiscal quarter or fiscal year starts in,
    /// 1 to 9999.
    #[param(example = 2027)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// The month, 1 to 12, for `period=month`.
    #[param(example = 3)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub month: Option<u32>,
    /// The fiscal quarter, 1 to 4, for `period=quarter`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarter: Option<u32>,
    /// The first day of a `custom` period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<NaiveDate>,
    /// The last day of a `custom` period, included; at most five years after `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<NaiveDate>,
    /// `none`, `previous`, `last_year` or `both` (the default).
    #[param(value_type = Option<String>, example = "both")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compare: Option<Compare>,
    /// `es` or `en`. Defaults to the settings' `report_language`.
    #[param(value_type = Option<String>, example = "es")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
    /// Only for point-in-time reports: the date the balances are read at. Refused by the income
    /// statement and the other flow reports.
    #[serde(skip_serializing_if = "Option::is_none")]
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

/// Why [`ReportQuery::resolve`] refused a query.
#[derive(Debug)]
pub enum QueryError {
    /// The query itself is wrong: a `422 validation_error` with `message`. `field` is the
    /// parameter to fix (`period`, `year`, `month`, `quarter`, `from`, `to` or `as_of`), `None`
    /// when no single one is at fault; `code` says what is wrong with it, in a word an app can
    /// match on: `required`, `out_of_range`, `not_allowed`, `date_range`, `period_too_long`,
    /// `as_of_outside` or `invalid_period`.
    Invalid {
        field: Option<&'static str>,
        code: &'static str,
        message: String,
    },
    /// The stored settings are broken: a server fault, not the client's.
    Server(ApiError),
}

impl From<QueryError> for ApiError {
    fn from(error: QueryError) -> ApiError {
        match error {
            QueryError::Invalid { message, .. } => ApiError::Validation(message),
            QueryError::Server(error) => error,
        }
    }
}

fn refuse<T>(
    field: Option<&'static str>,
    code: &'static str,
    message: &str,
) -> Result<T, QueryError> {
    Err(QueryError::Invalid {
        field,
        code,
        message: message.to_owned(),
    })
}

fn required<T>(value: Option<T>, field: &'static str, message: &str) -> Result<T, QueryError> {
    match value {
        Some(value) => Ok(value),
        None => refuse(Some(field), "required", message),
    }
}

fn year(value: Option<i32>, period: &str) -> Result<i32, QueryError> {
    let year = required(value, "year", &format!("period={period} requires year"))?;
    if !YEARS.contains(&year) {
        return refuse(
            Some("year"),
            "out_of_range",
            "year must be between 1 and 9999",
        );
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
    Ok(dates_of(calendar, spec)?)
}

fn dates_of(calendar: &FiscalCalendar, spec: &PeriodSpec) -> Result<DateRange, QueryError> {
    calendar
        .resolve(spec)
        .or_else(|_| refuse(None, "invalid_period", "the period is not a valid period"))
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
    fn spec(&self) -> Result<Option<PeriodSpec>, QueryError> {
        let Some(kind) = self.period else {
            let any = self.year.is_some()
                || self.month.is_some()
                || self.quarter.is_some()
                || self.from.is_some()
                || self.to.is_some();
            if any {
                return refuse(
                    Some("period"),
                    "required",
                    "year, month, quarter, from and to need a period",
                );
            }
            return Ok(None);
        };
        let extra = self.extra_fields(kind);
        if let Some(first) = extra.first() {
            let message = format!("this period does not take {}", extra.join(" or "));
            return refuse(Some(first), "not_allowed", &message);
        }
        let spec = match kind {
            PeriodKind::Month => {
                let year = year(self.year, "month")?;
                let month = required(self.month, "month", "period=month requires month")?;
                if !(1..=12).contains(&month) {
                    return refuse(
                        Some("month"),
                        "out_of_range",
                        "month must be between 1 and 12",
                    );
                }
                PeriodSpec::Month { year, month }
            }
            PeriodKind::Quarter => {
                let year = year(self.year, "quarter")?;
                let quarter = required(self.quarter, "quarter", "period=quarter requires quarter")?;
                if !(1..=4).contains(&quarter) {
                    return refuse(
                        Some("quarter"),
                        "out_of_range",
                        "quarter must be between 1 and 4",
                    );
                }
                PeriodSpec::Quarter { year, quarter }
            }
            PeriodKind::Year => PeriodSpec::Year {
                year: year(self.year, "year")?,
            },
            PeriodKind::Custom => {
                let from = required(self.from, "from", "period=custom requires from")?;
                let to = required(self.to, "to", "period=custom requires to")?;
                if from > to {
                    return refuse(Some("to"), "date_range", "from must not be after to");
                }
                for (field, date) in [("from", from), ("to", to)] {
                    if !YEARS.contains(&date.year()) {
                        return refuse(
                            Some(field),
                            "out_of_range",
                            "dates must be in the years 1 to 9999",
                        );
                    }
                }
                let limit = from.checked_add_months(Months::new(MAX_CUSTOM_MONTHS));
                if limit.is_none_or(|limit| to >= limit) {
                    return refuse(
                        Some("to"),
                        "period_too_long",
                        "a custom period can be at most five years long",
                    );
                }
                PeriodSpec::Custom(DateRange { from, to })
            }
        };
        Ok(Some(spec))
    }

    /// Checks the query and resolves it with the fiscal calendar and report language of
    /// `settings` and today's date. Every problem with the query is a
    /// [`QueryError::Invalid`] (a `422 validation_error`) that names the field at fault.
    ///
    /// - [`ReportKind::Flow`] (the income statement and the other reports over a span of time):
    ///   `period` is required and `as_of` is refused. `as_of` resolves to `range.to`, or today
    ///   when the period ends after today.
    /// - [`ReportKind::PointInTime`] (inventory, receivables, payables, money accounts, fixed
    ///   assets): `period` is optional. `as_of` defaults to the period's end cut at today, or to
    ///   today without a period. An explicit `as_of` must fall within the period when one is
    ///   given; without a period it is taken as sent and the range is its calendar month.
    ///
    /// `compare` defaults to `both` and `lang` to the settings' `report_language` (Spanish if
    /// that is somehow not a known code).
    pub fn resolve(
        &self,
        settings: &BusinessSettings,
        today: NaiveDate,
        kind: ReportKind,
    ) -> Result<ResolvedQuery, QueryError> {
        let calendar = calendar(settings).map_err(QueryError::Server)?;
        let compare = self.compare.unwrap_or_default();
        let lang = self
            .lang
            .or_else(|| Lang::from_key(&settings.report_language))
            .unwrap_or(Lang::Es);
        let spec = self.spec()?;
        if kind == ReportKind::Flow && self.as_of.is_some() {
            return refuse(
                Some("as_of"),
                "not_allowed",
                "as_of is only for point-in-time reports",
            );
        }
        let (spec, as_of) = match (spec, kind) {
            (None, ReportKind::Flow) => {
                return refuse(Some("period"), "required", "period is required");
            }
            (Some(spec), ReportKind::Flow) => {
                let range = dates_of(&calendar, &spec)?;
                (spec, range.to.min(today))
            }
            (Some(spec), ReportKind::PointInTime) => {
                let range = dates_of(&calendar, &spec)?;
                match self.as_of {
                    Some(as_of) if as_of < range.from || as_of > range.to => {
                        return refuse(
                            Some("as_of"),
                            "as_of_outside",
                            "as_of must be within the period",
                        );
                    }
                    Some(as_of) => (spec, as_of),
                    None => (spec, range.to.min(today)),
                }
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
        let range = dates_of(&calendar, &spec)?;
        Ok(ResolvedQuery {
            spec,
            range,
            compare,
            lang,
            as_of,
        })
    }
}

/// The width of a Sankey image, in px, and the one it has without `width`. The `#[param]`
/// attributes of the query structs below need literals, so they repeat these numbers; a test
/// checks that they agree.
const MIN_WIDTH: u32 = 400;
const MAX_WIDTH: u32 = 4000;
const DEFAULT_WIDTH: u32 = 1200;
/// The height of a Sankey image, in px, and the one it has without `height`.
const MIN_HEIGHT: u32 = 300;
const MAX_HEIGHT: u32 = 3000;
const DEFAULT_HEIGHT: u32 = 600;
/// How many pixels a PNG has per px of the SVG, and the default.
const MIN_SCALE: u32 = 1;
const MAX_SCALE: u32 = 3;
const DEFAULT_SCALE: u32 = 2;

/// The size parameters of `GET /reports/income-statement/sankey.svg`, as sent. They come with
/// the [`ReportQuery`] in one query string; see [`split`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct SankeySvgQuery {
    /// The width of the picture in px, 400 to 4000. Default 1200.
    #[param(minimum = 400, maximum = 4000, default = 1200)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// The height of the picture in px, 300 to 3000. Default 600.
    #[param(minimum = 300, maximum = 3000, default = 600)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// The size parameters of `GET /reports/income-statement/sankey.png`, as sent.
#[derive(Debug, Clone, Default, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct SankeyPngQuery {
    /// The width of the drawing in px, 400 to 4000. Default 1200.
    #[param(minimum = 400, maximum = 4000, default = 1200)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// The height of the drawing in px, 300 to 3000. Default 600.
    #[param(minimum = 300, maximum = 3000, default = 600)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// How many pixels of the PNG make one px of the drawing, 1 to 3. Default 2. The PNG is
    /// `width × scale` by `height × scale` pixels and has at most 16 000 000 of them.
    #[param(minimum = 1, maximum = 3, default = 2)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<u32>,
}

/// The canvas of a Sankey image in px, checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

fn bounded(
    name: &str,
    value: Option<u32>,
    range: RangeInclusive<u32>,
    default: u32,
) -> Result<u32, ApiError> {
    let value = value.unwrap_or(default);
    if range.contains(&value) {
        return Ok(value);
    }
    invalid(&format!(
        "{name} must be between {} and {}",
        range.start(),
        range.end()
    ))
}

impl ImageSize {
    fn new(width: Option<u32>, height: Option<u32>) -> Result<ImageSize, ApiError> {
        Ok(ImageSize {
            width: bounded("width", width, MIN_WIDTH..=MAX_WIDTH, DEFAULT_WIDTH)?,
            height: bounded("height", height, MIN_HEIGHT..=MAX_HEIGHT, DEFAULT_HEIGHT)?,
        })
    }

    /// The Sankey layout of this canvas: its size, with the default node width and gap.
    pub fn layout(self) -> LayoutOptions {
        LayoutOptions {
            width: i64::from(self.width) * 100,
            height: i64::from(self.height) * 100,
            ..LayoutOptions::default()
        }
    }
}

impl SankeySvgQuery {
    /// The canvas, a `422` when `width` or `height` is out of range.
    pub fn size(&self) -> Result<ImageSize, ApiError> {
        ImageSize::new(self.width, self.height)
    }
}

impl SankeyPngQuery {
    /// The canvas and the scale, a `422` when one is out of range or the PNG would have more
    /// than [`png::MAX_PIXELS`] pixels.
    pub fn size(&self) -> Result<(ImageSize, u32), ApiError> {
        let size = ImageSize::new(self.width, self.height)?;
        let scale = bounded("scale", self.scale, MIN_SCALE..=MAX_SCALE, DEFAULT_SCALE)?;
        let (width, height) = (size.width * scale, size.height * scale);
        if !png::fits(u64::from(width), u64::from(height)) {
            return invalid(&format!(
                "a PNG of {width} x {height} pixels is too large: at most {} pixels are \
                 allowed, so lower the width, the height or the scale",
                png::MAX_PIXELS
            ));
        }
        Ok((size, scale))
    }
}

/// Reads one query string that holds a [`ReportQuery`] and the parameters named in `own`, which
/// belong to `T`. (`serde` cannot flatten the one into the other: query values are strings that
/// a flattened struct would not parse as numbers.)
///
/// `ReportQuery` still refuses every parameter it does not know, so a misspelt name, or one of
/// `T`'s parameters on an endpoint that does not take it, is a `422`.
pub fn split<T: DeserializeOwned>(
    pairs: Vec<(String, String)>,
    own: &[&str],
) -> Result<(ReportQuery, T), ApiError> {
    let (own, report): (Vec<_>, Vec<_>) = pairs
        .into_iter()
        .partition(|(name, _)| own.contains(&name.as_str()));
    Ok((decode(&report)?, decode(&own)?))
}

fn decode<T: DeserializeOwned>(pairs: &[(String, String)]) -> Result<T, ApiError> {
    let query = serde_urlencoded::to_string(pairs)
        .map_err(|error| ApiError::Validation(format!("invalid query string: {error}")))?;
    serde_urlencoded::from_str(&query).map_err(|error| {
        ApiError::Validation(format!("Failed to deserialize query string: {error}"))
    })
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
        Ok(parse(query).resolve(&settings(1, "es"), day(2027, 4, 15), ReportKind::Flow)?)
    }

    fn point(query: &str) -> Result<ResolvedQuery, ApiError> {
        Ok(parse(query).resolve(
            &settings(1, "es"),
            day(2027, 4, 15),
            ReportKind::PointInTime,
        )?)
    }

    #[test]
    fn a_refused_query_names_its_field_and_code() {
        for (query, kind, field, code) in [
            (
                "period=month&month=3",
                ReportKind::Flow,
                Some("year"),
                "required",
            ),
            (
                "period=year&year=0",
                ReportKind::Flow,
                Some("year"),
                "out_of_range",
            ),
            (
                "period=month&year=2027",
                ReportKind::Flow,
                Some("month"),
                "required",
            ),
            (
                "period=month&year=2027&month=13",
                ReportKind::Flow,
                Some("month"),
                "out_of_range",
            ),
            (
                "period=quarter&year=2027&quarter=5",
                ReportKind::Flow,
                Some("quarter"),
                "out_of_range",
            ),
            (
                "period=custom&to=2027-03-31",
                ReportKind::Flow,
                Some("from"),
                "required",
            ),
            (
                "period=custom&from=2027-03-01",
                ReportKind::Flow,
                Some("to"),
                "required",
            ),
            (
                "period=custom&from=2027-03-02&to=2027-03-01",
                ReportKind::Flow,
                Some("to"),
                "date_range",
            ),
            (
                "period=custom&from=-0001-12-31&to=2027-03-01",
                ReportKind::Flow,
                Some("from"),
                "out_of_range",
            ),
            (
                "period=custom&from=9999-12-01&to=%2B10000-01-01",
                ReportKind::Flow,
                Some("to"),
                "out_of_range",
            ),
            (
                "period=custom&from=2020-01-01&to=2025-01-01",
                ReportKind::Flow,
                Some("to"),
                "period_too_long",
            ),
            (
                "year=2027",
                ReportKind::PointInTime,
                Some("period"),
                "required",
            ),
            (
                "period=year&year=2027&month=3",
                ReportKind::Flow,
                Some("month"),
                "not_allowed",
            ),
            ("year=2027", ReportKind::Flow, Some("period"), "required"),
            (
                "as_of=2027-03-31",
                ReportKind::Flow,
                Some("as_of"),
                "not_allowed",
            ),
            (
                "period=month&year=2027&month=3&as_of=2027-04-01",
                ReportKind::PointInTime,
                Some("as_of"),
                "as_of_outside",
            ),
        ] {
            let refused = parse(query).resolve(&settings(1, "es"), day(2027, 4, 15), kind);
            let Err(QueryError::Invalid {
                field: got_field,
                code: got_code,
                message,
            }) = refused
            else {
                panic!("{query} was not refused as invalid");
            };
            assert_eq!((got_field, got_code), (field, code), "{query}: {message}");
        }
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
    fn an_explicit_as_of_must_fall_within_the_period() {
        let inside = point("period=month&year=2027&month=3&as_of=2027-03-15").unwrap();
        assert_eq!(inside.as_of, day(2027, 3, 15));
        let first = point("period=month&year=2027&month=3&as_of=2027-03-01").unwrap();
        assert_eq!(first.as_of, day(2027, 3, 1));
        let last = point("period=month&year=2027&month=3&as_of=2027-03-31").unwrap();
        assert_eq!(last.as_of, day(2027, 3, 31));
        for query in [
            "period=month&year=2027&month=3&as_of=2025-01-01",
            "period=month&year=2027&month=3&as_of=2027-02-28",
            "period=month&year=2027&month=3&as_of=2027-04-01",
        ] {
            let Err(ApiError::Validation(message)) = point(query) else {
                panic!("{query} was accepted");
            };
            assert_eq!(message, "as_of must be within the period", "{query}");
        }
    }

    #[test]
    fn a_bad_stored_fiscal_month_is_a_server_fault() {
        let result = parse("period=year&year=2027").resolve(
            &settings(13, "es"),
            day(2027, 4, 15),
            ReportKind::Flow,
        );
        assert!(matches!(
            result,
            Err(QueryError::Server(ApiError::Backend(_)))
        ));
    }

    fn pairs(query: &str) -> Vec<(String, String)> {
        serde_urlencoded::from_str(query).unwrap()
    }

    fn png_size(query: &str) -> Result<(ImageSize, u32), ApiError> {
        let (_, sizes): (ReportQuery, SankeyPngQuery) =
            split(pairs(query), &["width", "height", "scale"])?;
        sizes.size()
    }

    fn svg_size(query: &str) -> Result<ImageSize, ApiError> {
        let (_, sizes): (ReportQuery, SankeySvgQuery) = split(pairs(query), &["width", "height"])?;
        sizes.size()
    }

    #[test]
    fn split_gives_each_struct_its_own_parameters() {
        let (report, sizes): (ReportQuery, SankeyPngQuery) = split(
            pairs("period=month&width=800&year=2027&scale=3&month=3&height=400&lang=en"),
            &["width", "height", "scale"],
        )
        .unwrap();
        assert_eq!(
            (report.year, report.month, report.lang),
            (Some(2027), Some(3), Some(Lang::En))
        );
        assert_eq!(
            (sizes.width, sizes.height, sizes.scale),
            (Some(800), Some(400), Some(3))
        );
        let resolved = report
            .resolve(&settings(1, "es"), day(2027, 4, 15), ReportKind::Flow)
            .unwrap();
        assert_eq!(resolved.lang, Lang::En);
    }

    #[test]
    fn split_keeps_refusing_unknown_and_foreign_parameters() {
        for query in [
            "period=month&year=2027&month=3&colour=red",
            "period=month&year=2027&month=3&scale=2",
            "period=month&year=2027&month=3&year=2028",
            "period=month&year=2027&month=3&width=800&width=900",
            "period=month&year=2027&month=3&width=wide",
            "period=month&year=2027&month=3&height=-5",
            "period=month&year=2027&month=3&height=",
        ] {
            let svg: Result<(ReportQuery, SankeySvgQuery), _> =
                split(pairs(query), &["width", "height"]);
            let outcome = svg.and_then(|(report, sizes)| {
                sizes.size()?;
                Ok(report.resolve(&settings(1, "es"), day(2027, 4, 15), ReportKind::Flow)?)
            });
            assert!(matches!(outcome, Err(ApiError::Validation(_))), "{query}");
        }
    }

    #[test]
    fn image_sizes_default_to_1200_by_600_at_scale_2() {
        assert_eq!(
            svg_size("").unwrap(),
            ImageSize {
                width: 1200,
                height: 600
            }
        );
        let (size, scale) = png_size("").unwrap();
        assert_eq!((size.width, size.height, scale), (1200, 600, 2));
        assert_eq!(size.layout(), LayoutOptions::default());
        let layout = svg_size("width=800&height=450").unwrap().layout();
        assert_eq!((layout.width, layout.height), (80_000, 45_000));
        assert_eq!(layout.node_width, LayoutOptions::default().node_width);
    }

    #[test]
    fn image_sizes_have_inclusive_bounds() {
        for ok in ["width=400", "width=4000", "height=300", "height=3000"] {
            assert!(svg_size(ok).is_ok(), "{ok}");
        }
        for bad in ["width=399", "width=4001", "height=299", "height=3001"] {
            assert!(
                matches!(svg_size(bad), Err(ApiError::Validation(_))),
                "{bad}"
            );
        }
        for ok in ["scale=1", "scale=2", "scale=3"] {
            assert!(
                png_size(&format!("width=400&height=300&{ok}")).is_ok(),
                "{ok}"
            );
        }
        for bad in ["scale=0", "scale=4"] {
            assert!(
                matches!(png_size(bad), Err(ApiError::Validation(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn documented_bounds_match_the_checked_ones() {
        fn documented<T: IntoParams>() -> Vec<serde_json::Value> {
            let parameters = T::into_params(|| Some(utoipa::openapi::path::ParameterIn::Query));
            parameters
                .iter()
                .map(|parameter| serde_json::to_value(parameter).unwrap())
                .collect()
        }
        let expected = [
            ("width", MIN_WIDTH, MAX_WIDTH, DEFAULT_WIDTH),
            ("height", MIN_HEIGHT, MAX_HEIGHT, DEFAULT_HEIGHT),
            ("scale", MIN_SCALE, MAX_SCALE, DEFAULT_SCALE),
        ];
        for (parameters, count) in [
            (documented::<SankeySvgQuery>(), 2),
            (documented::<SankeyPngQuery>(), 3),
        ] {
            assert_eq!(parameters.len(), count);
            for (parameter, (name, min, max, default)) in parameters.iter().zip(expected) {
                assert_eq!(parameter["name"], name);
                assert_eq!(parameter["schema"]["minimum"], min, "{name}");
                assert_eq!(parameter["schema"]["maximum"], max, "{name}");
                assert_eq!(parameter["schema"]["default"], default, "{name}");
            }
        }
    }

    #[test]
    fn png_pixels_are_capped_at_16_million() {
        assert!(png_size("width=4000&height=3000&scale=1").is_ok());
        assert!(png_size("width=4000&height=1000&scale=2").is_ok());
        assert!(png_size("width=2400&height=1666&scale=2").is_ok());
        let Err(ApiError::Validation(message)) = png_size("width=4000&height=1001&scale=2") else {
            panic!("over the cap");
        };
        assert!(message.contains("8000 x 2002"), "{message}");
        assert!(message.contains("16000000"), "{message}");
        for over in [
            "width=4000&height=3000",
            "width=4000&height=3000&scale=3",
            "width=2400&height=2000&scale=2",
        ] {
            assert!(
                matches!(png_size(over), Err(ApiError::Validation(_))),
                "{over}"
            );
        }
        assert!(svg_size("width=4000&height=3000").is_ok());
    }
}
