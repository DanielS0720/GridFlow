//! Amounts and percents as people type and read them: `"$1,234.56"`, `"16.5"`. Both languages
//! write `.` before the decimals and `,` between thousands. Everything is integer arithmetic;
//! no float ever touches an amount.

use crate::Currency;

/// Which signs a typed amount may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    /// Greater than zero.
    Positive,
    /// Zero or greater.
    NonNegative,
    /// Any value, including negatives.
    Any,
}

/// Why a text is not an amount or a percent. The app shows its own text for each variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("the amount is empty")]
    Empty,
    #[error("the amount is not written as a number")]
    InvalidFormat,
    #[error("at most {max} decimals are allowed")]
    TooManyDecimals { max: u32 },
    #[error("the amount cannot be negative")]
    Negative,
    #[error("the amount cannot be zero")]
    Zero,
    #[error("the amount is too large")]
    TooLarge,
}

/// Whether `text` is one or more ASCII digits.
fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether `text` is a whole number, either plain (`1234`) or with thousands groups (`1,234`):
/// one to three digits, then groups of exactly three. With groups the first one cannot start
/// with `0`: `0,125` is a decimal comma, not a thousands comma, and reading it as 125 would
/// make it a thousand times too large.
fn is_whole_number(text: &str, grouped: bool) -> bool {
    if !text.contains(',') {
        return is_digits(text);
    }
    if !grouped {
        return false;
    }
    let mut groups = text.split(',');
    let first_is_valid = groups
        .next()
        .is_some_and(|first| is_digits(first) && first.len() <= 3 && !first.starts_with('0'));
    first_is_valid && groups.all(|group| group.len() == 3 && is_digits(group))
}

/// The digits of `text` as a count of `10^-decimals` units, so that `"1,234.5"` with 2 decimals
/// is `123_450`. `text` has no sign and no currency mark. Digits after the first `decimals`
/// decimals must be zeros (`1.230` is `1.23`); any other digit there is
/// [`AmountError::TooManyDecimals`], and a count that does not fit in a `u64` is
/// [`AmountError::TooLarge`].
fn parse_scaled(text: &str, decimals: u32, grouped: bool) -> Result<u64, AmountError> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    if !is_whole_number(whole, grouped) || fraction.is_some_and(|digits| !is_digits(digits)) {
        return Err(AmountError::InvalidFormat);
    }
    let fraction = fraction.unwrap_or("");
    let kept_len = usize::try_from(decimals).map_err(|_| AmountError::TooLarge)?;
    let (kept, excess) = fraction.split_at(fraction.len().min(kept_len));
    if excess.bytes().any(|byte| byte != b'0') {
        return Err(AmountError::TooManyDecimals { max: decimals });
    }
    let digits = whole
        .bytes()
        .filter(u8::is_ascii_digit)
        .chain(kept.bytes())
        .chain(std::iter::repeat_n(b'0', kept_len - kept.len()));
    let mut total: u64 = 0;
    for digit in digits {
        total = total
            .checked_mul(10)
            .and_then(|shifted| shifted.checked_add(u64::from(digit - b'0')))
            .ok_or(AmountError::TooLarge)?;
    }
    Ok(total)
}

/// Reads an amount the way people type it into minor units of `currency`.
///
/// Surrounding whitespace is ignored. The text is an optional `-`, an optional `$`, digits with
/// optional `,` thousands groups (one to three digits, not starting with `0`, then groups of
/// exactly three), and an optional `.` with one or more decimals. Only `currency.minor_units()`
/// decimals can be non-zero: `1.230` is `1.23`, while `1.235` is
/// [`AmountError::TooManyDecimals`]. Anything else (`1.234,56`, `1,23`, `0,125`, `1 234`, `.5`,
/// `5.`) is [`AmountError::InvalidFormat`], so a typo is never read as a different amount (and
/// a decimal comma never as thousands). A value that is not allowed by `sign` is
/// [`AmountError::Negative`] or [`AmountError::Zero`]; one that does not fit in an `i64` is
/// [`AmountError::TooLarge`]. `-0` is zero.
pub fn parse_amount(text: &str, currency: Currency, sign: Sign) -> Result<i64, AmountError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AmountError::Empty);
    }
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let digits = unsigned.strip_prefix('$').unwrap_or(unsigned);
    let magnitude = parse_scaled(digits, currency.minor_units(), true)?;
    let minor = if negative {
        0_i64
            .checked_sub_unsigned(magnitude)
            .ok_or(AmountError::TooLarge)?
    } else {
        i64::try_from(magnitude).map_err(|_| AmountError::TooLarge)?
    };
    match sign {
        Sign::Any => Ok(minor),
        Sign::NonNegative if minor < 0 => Err(AmountError::Negative),
        Sign::NonNegative => Ok(minor),
        Sign::Positive if minor < 0 => Err(AmountError::Negative),
        Sign::Positive if minor == 0 => Err(AmountError::Zero),
        Sign::Positive => Ok(minor),
    }
}

/// Digits with a comma every three from the right: `1234567` becomes `1,234,567`.
fn group_thousands(digits: &str) -> String {
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// Writes `minor` units of `currency` as `1,234.56` (`-1,234.56` when negative), with the
/// currency's number of decimals and no currency sign: JPY `1235` is `1,235`.
///
/// Every `i64`, `i64::MIN` included, is written exactly. [`parse_amount`] reads the text back to
/// the same value.
pub fn format_amount(minor: i64, currency: Currency) -> String {
    let decimals = currency.minor_units() as usize;
    let digits = format!("{:0>width$}", minor.unsigned_abs(), width = decimals + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    let sign = if minor < 0 { "-" } else { "" };
    let whole = group_thousands(whole);
    if decimals == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

const PERCENT_DECIMALS: u32 = 2;
const MAX_PERCENT_BP: u64 = 10_000;

/// Reads a percentage into basis points: `"16"` is `1600`, `"16.5"` is `1650`.
///
/// Surrounding whitespace is ignored. The text is digits with an optional `.` and one or two
/// decimals, then one optional `%` (spaces before it are fine: `16 %`); no `$`, no thousands
/// commas. A third decimal that is not zero is [`AmountError::TooManyDecimals`], a negative
/// value is [`AmountError::Negative`] and more than 100 is [`AmountError::TooLarge`].
pub fn parse_percent_bp(text: &str) -> Result<u32, AmountError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AmountError::Empty);
    }
    let text = text.strip_suffix('%').map_or(text, str::trim_end);
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let bp = parse_scaled(digits, PERCENT_DECIMALS, false)?;
    if bp == 0 {
        return Ok(0);
    }
    if negative {
        return Err(AmountError::Negative);
    }
    if bp > MAX_PERCENT_BP {
        return Err(AmountError::TooLarge);
    }
    u32::try_from(bp).map_err(|_| AmountError::TooLarge)
}

/// Writes basis points as a percentage without trailing zeros: `1600` is `16`, `1650` is `16.5`,
/// `1605` is `16.05`.
pub fn format_percent_bp(bp: u32) -> String {
    let whole = bp / 100;
    let hundredths = bp % 100;
    if hundredths == 0 {
        whole.to_string()
    } else if hundredths.is_multiple_of(10) {
        format!("{whole}.{}", hundredths / 10)
    } else {
        format!("{whole}.{hundredths:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    fn mxn(text: &str, sign: Sign) -> Result<i64, AmountError> {
        parse_amount(text, currency("MXN"), sign)
    }

    fn jpy(text: &str, sign: Sign) -> Result<i64, AmountError> {
        parse_amount(text, currency("JPY"), sign)
    }

    #[test]
    fn parses_what_people_type() {
        assert_eq!(mxn(" 1234 ", Sign::Positive), Ok(123_400));
        assert_eq!(mxn("$1,234.5", Sign::Positive), Ok(123_450));
        assert_eq!(mxn("0.05", Sign::Positive), Ok(5));
        assert_eq!(mxn("1,234,567.89", Sign::Positive), Ok(123_456_789));
        assert_eq!(jpy("1,235", Sign::Positive), Ok(1_235));
        assert_eq!(mxn("1234.56", Sign::Positive), Ok(123_456));
        assert_eq!(mxn("999,999", Sign::Positive), Ok(99_999_900));
        assert_eq!(mxn("12,345", Sign::Positive), Ok(1_234_500));
        assert_eq!(mxn("007", Sign::Positive), Ok(700));
        assert_eq!(mxn("5.10", Sign::Positive), Ok(510));
        assert_eq!(mxn("\t5\n", Sign::Positive), Ok(500));
        assert_eq!(
            mxn("0000000000000000000000000000000001", Sign::Positive),
            Ok(100)
        );
    }

    #[test]
    fn the_sign_and_the_currency_mark_come_in_that_order() {
        assert_eq!(mxn("-$1,234.50", Sign::Any), Ok(-123_450));
        assert_eq!(mxn("-1,234.50", Sign::Any), Ok(-123_450));
        assert_eq!(mxn("$-5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("$$5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("--5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("+5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("-", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("$", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("-$", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("- 5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("$ 5", Sign::Any), Err(AmountError::InvalidFormat));
    }

    #[test]
    fn refuses_ambiguous_text() {
        for text in [
            "1.234,56",
            "1,23",
            "12,34.5",
            "1..2",
            "abc",
            "1 234",
            "1,2345",
            "1234,567",
            ",123",
            "1,",
            "1,,234",
            "1,234,56",
            "5.",
            ".5",
            ".",
            "1.2.3",
            "1e3",
            "5%",
            "\u{ff15}",
            "1\u{a0}234",
            "0,125",
            "00,000",
            "0,5",
            "01,000",
            "0,000",
            "5\u{200b}0",
            "\u{200b}5",
        ] {
            assert_eq!(
                mxn(text, Sign::Any),
                Err(AmountError::InvalidFormat),
                "{text:?}"
            );
        }
        assert_eq!(mxn("", Sign::Any), Err(AmountError::Empty));
        assert_eq!(mxn("   ", Sign::Any), Err(AmountError::Empty));
        assert_eq!(
            mxn("1.234", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            mxn("1.235", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            mxn("0.125", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            mxn("1.2301", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            jpy("1.5", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 0 })
        );
        assert_eq!(jpy("1.", Sign::Any), Err(AmountError::InvalidFormat));
    }

    #[test]
    fn a_decimal_comma_is_never_read_as_thousands() {
        for text in ["0,125", "00,000", "0,5", "01,000", "0,000", "0,125.50"] {
            assert_eq!(
                mxn(text, Sign::Any),
                Err(AmountError::InvalidFormat),
                "{text:?}"
            );
        }
        assert_eq!(
            mxn("0.125", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(mxn("1,000", Sign::Any), Ok(100_000));
        assert_eq!(mxn("10,000", Sign::Any), Ok(1_000_000));
        assert_eq!(mxn("100,000.5", Sign::Any), Ok(10_000_050));
        assert_eq!(mxn("0", Sign::Any), Ok(0));
        assert_eq!(mxn("0.5", Sign::Any), Ok(50));
    }

    #[test]
    fn zeros_beyond_the_currency_decimals_are_accepted() {
        assert_eq!(jpy("1,500.00", Sign::Positive), Ok(1_500));
        assert_eq!(jpy("1,500.0", Sign::Positive), Ok(1_500));
        assert_eq!(jpy("1500.000", Sign::Positive), Ok(1_500));
        assert_eq!(mxn("1.230", Sign::Positive), Ok(123));
        assert_eq!(mxn("1.2300", Sign::Positive), Ok(123));
        assert_eq!(mxn("5.000", Sign::Positive), Ok(500));
        assert_eq!(mxn("0.000", Sign::Positive), Err(AmountError::Zero));
        assert_eq!(mxn("0.000", Sign::Any), Ok(0));
        assert_eq!(mxn("$1,234.500", Sign::Any), Ok(123_450));
        assert_eq!(mxn("-1.230", Sign::Any), Ok(-123));
        assert_eq!(
            mxn("1.235", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            mxn("1.2301", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(
            jpy("1.5", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 0 })
        );
        assert_eq!(
            jpy("1.05", Sign::Any),
            Err(AmountError::TooManyDecimals { max: 0 })
        );
        assert_eq!(jpy("1.", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("92,233,720,368,547,758.070", Sign::Any), Ok(i64::MAX));
        assert_eq!(mxn(&format!("1.{}", "0".repeat(500)), Sign::Any), Ok(100));
    }

    #[test]
    fn unicode_spaces_only_count_at_the_ends() {
        assert_eq!(mxn("\u{a0}5\u{a0}", Sign::Positive), Ok(500));
        assert_eq!(mxn("\u{a0}\u{a0}5", Sign::Positive), Ok(500));
        assert_eq!(mxn("\u{a0}", Sign::Any), Err(AmountError::Empty));
        assert_eq!(mxn("5\u{a0}0", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(
            mxn("5\u{200b}0", Sign::Any),
            Err(AmountError::InvalidFormat)
        );
        assert_eq!(mxn("\u{200b}5", Sign::Any), Err(AmountError::InvalidFormat));
        assert_eq!(mxn("5\u{200b}", Sign::Any), Err(AmountError::InvalidFormat));
    }

    #[test]
    fn sign_rules() {
        assert_eq!(mxn("-5", Sign::Positive), Err(AmountError::Negative));
        assert_eq!(mxn("-5", Sign::NonNegative), Err(AmountError::Negative));
        assert_eq!(mxn("0", Sign::Positive), Err(AmountError::Zero));
        assert_eq!(mxn("0.00", Sign::Positive), Err(AmountError::Zero));
        assert_eq!(mxn("-0", Sign::Positive), Err(AmountError::Zero));
        assert_eq!(mxn("0", Sign::NonNegative), Ok(0));
        assert_eq!(mxn("-0", Sign::NonNegative), Ok(0));
        assert_eq!(mxn("0", Sign::Any), Ok(0));
        assert_eq!(mxn("-5", Sign::Any), Ok(-500));
        assert_eq!(mxn("5", Sign::Any), Ok(500));
        assert_eq!(mxn("0.01", Sign::Positive), Ok(1));
    }

    #[test]
    fn huge_amounts_are_refused() {
        assert_eq!(
            mxn("12345678901234567890", Sign::Positive),
            Err(AmountError::TooLarge)
        );
        assert_eq!(
            mxn("99999999999999999999", Sign::Any),
            Err(AmountError::TooLarge)
        );
        assert_eq!(
            mxn("-99999999999999999999", Sign::Any),
            Err(AmountError::TooLarge)
        );
        assert_eq!(mxn(&"9".repeat(60), Sign::Any), Err(AmountError::TooLarge));
        assert_eq!(
            jpy("9,223,372,036,854,775,808", Sign::Any),
            Err(AmountError::TooLarge)
        );
        assert_eq!(
            mxn("92,233,720,368,547,758.08", Sign::Any),
            Err(AmountError::TooLarge)
        );
    }

    #[test]
    fn the_whole_i64_range_is_accepted() {
        assert_eq!(mxn("92,233,720,368,547,758.07", Sign::Any), Ok(i64::MAX));
        assert_eq!(mxn("-92,233,720,368,547,758.08", Sign::Any), Ok(i64::MIN));
        assert_eq!(jpy("9,223,372,036,854,775,807", Sign::Any), Ok(i64::MAX));
        assert_eq!(jpy("-9,223,372,036,854,775,808", Sign::Any), Ok(i64::MIN));
    }

    #[test]
    fn formats_with_grouping_and_the_currency_decimals() {
        let mxn = currency("MXN");
        assert_eq!(format_amount(123_456, mxn), "1,234.56");
        assert_eq!(format_amount(-123_456, mxn), "-1,234.56");
        assert_eq!(format_amount(0, mxn), "0.00");
        assert_eq!(format_amount(5, mxn), "0.05");
        assert_eq!(format_amount(-5, mxn), "-0.05");
        assert_eq!(format_amount(100, mxn), "1.00");
        assert_eq!(format_amount(99_999, mxn), "999.99");
        assert_eq!(format_amount(100_000, mxn), "1,000.00");
        assert_eq!(format_amount(100_000_000, mxn), "1,000,000.00");
        assert_eq!(format_amount(i64::MAX, mxn), "92,233,720,368,547,758.07");
        assert_eq!(format_amount(i64::MIN, mxn), "-92,233,720,368,547,758.08");
        let jpy = currency("JPY");
        assert_eq!(format_amount(1_235, jpy), "1,235");
        assert_eq!(format_amount(-1_235, jpy), "-1,235");
        assert_eq!(format_amount(0, jpy), "0");
        assert_eq!(format_amount(999, jpy), "999");
        assert_eq!(format_amount(i64::MIN, jpy), "-9,223,372,036,854,775,808");
    }

    #[test]
    fn format_round_trips() {
        let values = [
            0,
            1,
            -1,
            5,
            -5,
            99,
            100,
            -100,
            999,
            1_000,
            99_999,
            100_000,
            123_456,
            -123_456,
            100_000_000,
            123_456_789,
            i64::MAX,
            i64::MIN,
            i64::MAX - 1,
            i64::MIN + 1,
        ];
        for code in ["MXN", "USD", "JPY", "CLP"] {
            let currency = currency(code);
            for value in values {
                let text = format_amount(value, currency);
                assert_eq!(
                    parse_amount(&text, currency, Sign::Any),
                    Ok(value),
                    "{code} {value} -> {text}"
                );
            }
        }
    }

    #[test]
    fn percents() {
        assert_eq!(parse_percent_bp("16"), Ok(1_600));
        assert_eq!(parse_percent_bp("16.5"), Ok(1_650));
        assert_eq!(parse_percent_bp(" 16.05 "), Ok(1_605));
        assert_eq!(parse_percent_bp("0"), Ok(0));
        assert_eq!(parse_percent_bp("0.01"), Ok(1));
        assert_eq!(parse_percent_bp("100"), Ok(10_000));
        assert_eq!(parse_percent_bp("100.00"), Ok(10_000));
        assert_eq!(parse_percent_bp("-0"), Ok(0));
        assert_eq!(parse_percent_bp(""), Err(AmountError::Empty));
        assert_eq!(parse_percent_bp("  "), Err(AmountError::Empty));
        assert_eq!(
            parse_percent_bp("16.555"),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        assert_eq!(parse_percent_bp("-5"), Err(AmountError::Negative));
        assert_eq!(parse_percent_bp("101"), Err(AmountError::TooLarge));
        assert_eq!(parse_percent_bp("100.01"), Err(AmountError::TooLarge));
        assert_eq!(
            parse_percent_bp(&"9".repeat(40)),
            Err(AmountError::TooLarge)
        );
        assert_eq!(parse_percent_bp("16%"), Ok(1_600));
        assert_eq!(parse_percent_bp("16 %"), Ok(1_600));
        assert_eq!(parse_percent_bp(" 16.5% "), Ok(1_650));
        assert_eq!(parse_percent_bp("16.50"), Ok(1_650));
        assert_eq!(parse_percent_bp("16.500"), Ok(1_650));
        assert_eq!(parse_percent_bp("0%"), Ok(0));
        assert_eq!(parse_percent_bp("100 %"), Ok(10_000));
        assert_eq!(parse_percent_bp("-5%"), Err(AmountError::Negative));
        assert_eq!(parse_percent_bp("101%"), Err(AmountError::TooLarge));
        assert_eq!(
            parse_percent_bp("16.555%"),
            Err(AmountError::TooManyDecimals { max: 2 })
        );
        for text in [
            "abc", "1,6", "$16", "1,000", ".5", "5.", "1 6", "16,5", "%16", "16%%", "16% %", "%",
            " % ", "-%", "% 16", "16 5%", "%16%",
        ] {
            assert_eq!(
                parse_percent_bp(text),
                Err(AmountError::InvalidFormat),
                "{text:?}"
            );
        }
        assert_eq!(format_percent_bp(1_600), "16");
        assert_eq!(format_percent_bp(1_650), "16.5");
        assert_eq!(format_percent_bp(1_605), "16.05");
        assert_eq!(format_percent_bp(1_625), "16.25");
        assert_eq!(format_percent_bp(0), "0");
        assert_eq!(format_percent_bp(1), "0.01");
        assert_eq!(format_percent_bp(50), "0.5");
        assert_eq!(format_percent_bp(10_000), "100");
        assert_eq!(format_percent_bp(u32::MAX), "42949672.95");
        for bp in [0, 1, 9, 10, 50, 99, 100, 1_605, 1_650, 1_600, 9_999, 10_000] {
            assert_eq!(parse_percent_bp(&format_percent_bp(bp)), Ok(bp), "{bp}");
        }
    }

    #[test]
    fn errors_read_in_english() {
        assert_eq!(AmountError::Empty.to_string(), "the amount is empty");
        assert_eq!(
            AmountError::InvalidFormat.to_string(),
            "the amount is not written as a number"
        );
        assert_eq!(
            AmountError::TooManyDecimals { max: 2 }.to_string(),
            "at most 2 decimals are allowed"
        );
        assert_eq!(
            AmountError::Negative.to_string(),
            "the amount cannot be negative"
        );
        assert_eq!(AmountError::Zero.to_string(), "the amount cannot be zero");
        assert_eq!(AmountError::TooLarge.to_string(), "the amount is too large");
    }
}
