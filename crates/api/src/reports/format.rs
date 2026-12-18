//! How amounts, percentages and dates are written in a report. Mexican Spanish and English use
//! the same separators (`1,234.56`), so only words such as month names differ.

use chrono::{Datelike, NaiveDate};
use gridflow_core::{Currency, DateRange};

use super::i18n::Lang;

const MONTHS_ES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The symbol written before an amount, or the code and a space when the currency has no
/// symbol of its own here.
fn symbol(currency: Currency) -> String {
    match currency.code() {
        "MXN" | "USD" | "CAD" | "AUD" => "$".to_owned(),
        "EUR" => "€".to_owned(),
        "GBP" => "£".to_owned(),
        "JPY" => "¥".to_owned(),
        code => format!("{code} "),
    }
}

/// Digits with a comma every three from the right: `1234567` → `1,234,567`.
fn grouped(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// An amount in minor units of `currency`, with the sign first: `$1,234.56`, `-$1,234.56`. The
/// separators are the same in both languages.
pub fn money(amount: i64, currency: Currency, _lang: Lang) -> String {
    let magnitude = i128::from(amount).unsigned_abs();
    let scale = 10u128.pow(currency.minor_units());
    let major = grouped(&(magnitude / scale).to_string());
    let sign = if amount < 0 { "-" } else { "" };
    let symbol = symbol(currency);
    if currency.minor_units() == 0 {
        return format!("{sign}{symbol}{major}");
    }
    let width = usize::try_from(currency.minor_units()).unwrap_or(2);
    let minor = magnitude % scale;
    format!("{sign}{symbol}{major}.{minor:0width$}")
}

/// Basis points as a percentage with one decimal, rounded half away from zero: `2500` →
/// `25.0%`, `3333` → `33.3%`, `-2500` → `-25.0%`.
pub fn percent_bp(bp: i64) -> String {
    let magnitude = i128::from(bp).unsigned_abs();
    let tenths = (magnitude + 5) / 10;
    let sign = if bp < 0 && tenths > 0 { "-" } else { "" };
    format!("{sign}{}.{}%", tenths / 10, tenths % 10)
}

/// The name of a month (1 = January) in `lang`, lower case in Spanish.
pub fn month_name(month: u32, lang: Lang) -> &'static str {
    let names = match lang {
        Lang::Es => &MONTHS_ES,
        Lang::En => &MONTHS_EN,
    };
    usize::try_from(month)
        .ok()
        .and_then(|m| m.checked_sub(1))
        .and_then(|index| names.get(index))
        .copied()
        .unwrap_or("")
}

/// A date in words: `31 de marzo de 2027` or `March 31, 2027`.
pub fn date(d: NaiveDate, lang: Lang) -> String {
    let month = month_name(d.month(), lang);
    match lang {
        Lang::Es => format!("{} de {month} de {}", d.day(), d.year()),
        Lang::En => format!("{month} {}, {}", d.day(), d.year()),
    }
}

/// A date range in words: `1 de marzo de 2027 al 31 de marzo de 2027` or
/// `March 1, 2027 to March 31, 2027`.
pub fn range(r: DateRange, lang: Lang) -> String {
    let joiner = match lang {
        Lang::Es => "al",
        Lang::En => "to",
    };
    format!("{} {joiner} {}", date(r.from, lang), date(r.to, lang))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn money_formats() {
        let mxn = currency("MXN");
        assert_eq!(money(-123_456, mxn, Lang::Es), "-$1,234.56");
        assert_eq!(money(123_456, mxn, Lang::Es), "$1,234.56");
        assert_eq!(money(123_456, mxn, Lang::En), "$1,234.56");
        assert_eq!(money(0, mxn, Lang::Es), "$0.00");
        assert_eq!(money(5, mxn, Lang::Es), "$0.05");
        assert_eq!(money(-5, mxn, Lang::En), "-$0.05");
        assert_eq!(money(100_000_000, mxn, Lang::Es), "$1,000,000.00");
        assert_eq!(money(99_999, mxn, Lang::Es), "$999.99");
        assert_eq!(
            money(i64::MIN, mxn, Lang::Es),
            "-$92,233,720,368,547,758.08"
        );
        assert_eq!(money(123_456, currency("EUR"), Lang::En), "€1,234.56");
        assert_eq!(money(1_234, currency("JPY"), Lang::En), "¥1,234");
    }

    #[test]
    fn percentages_have_one_decimal() {
        assert_eq!(percent_bp(2_500), "25.0%");
        assert_eq!(percent_bp(3_333), "33.3%");
        assert_eq!(percent_bp(6_667), "66.7%");
        assert_eq!(percent_bp(-2_500), "-25.0%");
        assert_eq!(percent_bp(5), "0.1%");
        assert_eq!(percent_bp(-5), "-0.1%");
        assert_eq!(percent_bp(4), "0.0%");
        assert_eq!(percent_bp(-4), "0.0%");
        assert_eq!(percent_bp(0), "0.0%");
        assert_eq!(percent_bp(10_000), "100.0%");
        assert_eq!(percent_bp(i64::MIN), "-92233720368547758.1%");
    }

    #[test]
    fn dates_in_both_languages() {
        assert_eq!(date(day(2027, 3, 31), Lang::Es), "31 de marzo de 2027");
        assert_eq!(date(day(2027, 3, 31), Lang::En), "March 31, 2027");
        assert_eq!(date(day(2028, 2, 29), Lang::Es), "29 de febrero de 2028");
        assert_eq!(date(day(2027, 1, 1), Lang::En), "January 1, 2027");
        let quarter = DateRange::new(day(2027, 1, 1), day(2027, 3, 31)).unwrap();
        assert_eq!(
            range(quarter, Lang::Es),
            "1 de enero de 2027 al 31 de marzo de 2027"
        );
        assert_eq!(
            range(quarter, Lang::En),
            "January 1, 2027 to March 31, 2027"
        );
        assert_eq!(month_name(12, Lang::Es), "diciembre");
        assert_eq!(month_name(13, Lang::En), "");
        assert_eq!(month_name(0, Lang::En), "");
    }
}
