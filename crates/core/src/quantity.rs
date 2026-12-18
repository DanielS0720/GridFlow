use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use rust_decimal::Decimal;

use crate::{CoreError, round_to_minor};

const MILLI_PER_UNIT: i64 = 1000;
const DECIMALS: usize = 3;

/// An amount of goods in thousandths of a unit (`1.5` is stored as `1_500`), so fractional
/// quantities never touch floating point.
///
/// A quantity is a plain count: it can be negative (for example the result of
/// [`Quantity::checked_sub`]), but only non-negative values can be parsed, and the string form
/// used by serde (`"1.5"`) is the same text [`Quantity::parse`] reads. Callers that need a
/// positive quantity check [`Quantity::is_positive`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantity(i64);

impl Quantity {
    pub const ZERO: Quantity = Quantity(0);

    /// Builds a quantity from thousandths of a unit.
    pub const fn from_milli(milli: i64) -> Quantity {
        Quantity(milli)
    }

    /// The quantity in thousandths of a unit.
    pub const fn milli(self) -> i64 {
        self.0
    }

    /// Parses plain decimal text such as `"2"` or `"1.5"` with at most three decimals.
    ///
    /// The rule is textual, like [`crate::ExchangeRate::parse`]: the fractional part may have at
    /// most three digits, so `"1.5000"` is rejected even though no value is lost. Signs,
    /// exponents, separators, a bare or trailing dot and surrounding whitespace are rejected too,
    /// and so is a value too large for thousandths to fit in an `i64`. The value is built with
    /// integer arithmetic only.
    pub fn parse(text: &str) -> Result<Quantity, CoreError> {
        let (whole, fraction) = match text.split_once('.') {
            Some((_, "")) => return Err(CoreError::InvalidQuantity),
            Some(parts) => parts,
            None => (text, ""),
        };
        let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        if whole.is_empty()
            || !all_digits(whole)
            || !all_digits(fraction)
            || fraction.len() > DECIMALS
        {
            return Err(CoreError::InvalidQuantity);
        }

        let whole: i64 = whole.parse().map_err(|_| CoreError::InvalidQuantity)?;
        let fraction_milli: i64 = if fraction.is_empty() {
            0
        } else {
            let digits: i64 = fraction.parse().map_err(|_| CoreError::InvalidQuantity)?;
            digits * 10_i64.pow((DECIMALS - fraction.len()) as u32)
        };
        let milli = whole
            .checked_mul(MILLI_PER_UNIT)
            .and_then(|whole_milli| whole_milli.checked_add(fraction_milli))
            .ok_or(CoreError::InvalidQuantity)?;
        Ok(Quantity(milli))
    }

    /// The sum of two quantities, or [`CoreError::Overflow`] if it does not fit.
    pub fn checked_add(self, other: Quantity) -> Result<Quantity, CoreError> {
        self.0
            .checked_add(other.0)
            .map(Quantity)
            .ok_or(CoreError::Overflow)
    }

    /// The difference of two quantities, or [`CoreError::Overflow`] if it does not fit. The
    /// result may be negative.
    pub fn checked_sub(self, other: Quantity) -> Result<Quantity, CoreError> {
        self.0
            .checked_sub(other.0)
            .map(Quantity)
            .ok_or(CoreError::Overflow)
    }

    /// Whether the quantity has no fractional part.
    pub const fn is_whole(self) -> bool {
        self.0 % MILLI_PER_UNIT == 0
    }

    /// Whether the quantity is greater than zero.
    pub const fn is_positive(self) -> bool {
        self.0 > 0
    }

    /// `self × unit_price`, an amount in the minor units `unit_price` is in, rounded once, half
    /// away from zero. A result that does not fit in an `i64` is [`CoreError::Overflow`].
    pub fn times_price(self, unit_price: i64) -> Result<i64, CoreError> {
        let value = Decimal::from(self.0)
            .checked_mul(Decimal::from(unit_price))
            .and_then(|scaled| scaled.checked_div(Decimal::from(MILLI_PER_UNIT)))
            .ok_or(CoreError::Overflow)?;
        round_to_minor(value, 0)
    }
}

/// The shortest decimal text that reads back to the same value: `2`, `1.5`, `0.125`.
impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        let unit = MILLI_PER_UNIT.unsigned_abs();
        let whole = magnitude / unit;
        let fraction = magnitude % unit;
        if fraction == 0 {
            write!(f, "{sign}{whole}")
        } else {
            let digits = format!("{fraction:0width$}", width = DECIMALS);
            write!(f, "{sign}{whole}.{}", digits.trim_end_matches('0'))
        }
    }
}

impl Serialize for Quantity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

struct QuantityVisitor;

impl Visitor<'_> for QuantityVisitor {
    type Value = Quantity;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a decimal quantity string with at most three decimals")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Quantity, E> {
        Quantity::parse(value).map_err(de::Error::custom)
    }
}

/// Reads the string form only; a JSON number is rejected. The error text is fixed and never
/// echoes the input.
impl<'de> Deserialize<'de> for Quantity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Quantity, D::Error> {
        deserializer.deserialize_str(QuantityVisitor)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn q(milli: i64) -> Quantity {
        Quantity::from_milli(milli)
    }

    #[test]
    fn times_price_multiplies_and_rounds_once_half_away_from_zero() {
        assert_eq!(q(2000).times_price(50_000), Ok(100_000));
        assert_eq!(q(1500).times_price(333), Ok(500));
        assert_eq!(q(1).times_price(500), Ok(1));
        assert_eq!(q(1).times_price(499), Ok(0));
        assert_eq!(q(125).times_price(4), Ok(1));
        assert_eq!(q(-1500).times_price(333), Ok(-500));
        assert_eq!(q(0).times_price(10), Ok(0));
        assert_eq!(q(1000).times_price(i64::MAX), Ok(i64::MAX));
    }

    #[test]
    fn times_price_overflow_is_an_error() {
        assert_eq!(q(2000).times_price(i64::MAX), Err(CoreError::Overflow));
        assert_eq!(q(i64::MAX).times_price(i64::MAX), Err(CoreError::Overflow));
    }

    #[test]
    fn quantity_parses_up_to_three_decimals() {
        assert_eq!(Quantity::parse("2").unwrap().milli(), 2000);
        assert_eq!(Quantity::parse("1.5").unwrap().milli(), 1500);
        assert_eq!(Quantity::parse("0.125").unwrap().milli(), 125);
        assert_eq!(Quantity::parse("007").unwrap().milli(), 7000);
        for text in ["1.0001", "-1", "+1", "1e3", "", ".", "1.", " 1"] {
            assert_eq!(
                Quantity::parse(text),
                Err(CoreError::InvalidQuantity),
                "{text:?}"
            );
        }
    }

    #[test]
    fn parses_zero_and_padded_fractions() {
        assert_eq!(Quantity::parse("0").unwrap(), Quantity::ZERO);
        assert_eq!(Quantity::parse("0.000").unwrap(), Quantity::ZERO);
        assert_eq!(Quantity::parse("1.500").unwrap().milli(), 1500);
        assert_eq!(Quantity::parse("0.001").unwrap().milli(), 1);
        assert_eq!(Quantity::parse("0.010").unwrap().milli(), 10);
        assert_eq!(Quantity::parse("12.34").unwrap().milli(), 12_340);
    }

    #[test]
    fn rejects_malformed_quantities() {
        for text in [
            "1.5000",
            "1.0000",
            ".5",
            "1 ",
            "1,5",
            "1_0",
            "1.2.3",
            "abc",
            "-0",
            "-0.5",
            "0x10",
            "1.5e2",
            "\u{ff11}",
            "1.\u{ff15}",
            "1\n",
        ] {
            assert_eq!(
                Quantity::parse(text),
                Err(CoreError::InvalidQuantity),
                "{text:?}"
            );
        }
    }

    #[test]
    fn parse_accepts_the_largest_representable_quantity_and_nothing_beyond() {
        assert_eq!(
            Quantity::parse("9223372036854775.807").unwrap().milli(),
            i64::MAX
        );
        for text in [
            "9223372036854775.808",
            "9223372036854776",
            "99999999999999999999999999999999",
        ] {
            assert_eq!(
                Quantity::parse(text),
                Err(CoreError::InvalidQuantity),
                "{text:?}"
            );
        }
    }

    #[test]
    fn quantity_displays_shortest() {
        assert_eq!(q(2000).to_string(), "2");
        assert_eq!(q(1500).to_string(), "1.5");
        assert_eq!(q(125).to_string(), "0.125");
        let json = serde_json::to_string(&q(1500)).unwrap();
        assert_eq!(json, "\"1.5\"");
        let back: Quantity = serde_json::from_str(&json).unwrap();
        assert_eq!(back, q(1500));
    }

    #[test]
    fn display_keeps_inner_zeros_and_drops_trailing_ones() {
        assert_eq!(q(0).to_string(), "0");
        assert_eq!(q(1).to_string(), "0.001");
        assert_eq!(q(10).to_string(), "0.01");
        assert_eq!(q(100).to_string(), "0.1");
        assert_eq!(q(1001).to_string(), "1.001");
        assert_eq!(q(1010).to_string(), "1.01");
        assert_eq!(q(12_340).to_string(), "12.34");
        assert_eq!(q(i64::MAX).to_string(), "9223372036854775.807");
    }

    #[test]
    fn negative_quantities_display_with_a_sign() {
        assert_eq!(q(-1500).to_string(), "-1.5");
        assert_eq!(q(-1).to_string(), "-0.001");
        assert_eq!(q(-2000).to_string(), "-2");
        assert_eq!(q(i64::MIN).to_string(), "-9223372036854775.808");
    }

    #[test]
    fn display_and_parse_round_trip() {
        for milli in [0, 1, 10, 100, 999, 1000, 1001, 1500, 12_340, i64::MAX] {
            let shown = q(milli).to_string();
            assert_eq!(Quantity::parse(&shown).unwrap().milli(), milli, "{shown}");
        }
    }

    #[test]
    fn serde_uses_decimal_strings_and_never_numbers() {
        assert_eq!(serde_json::to_string(&Quantity::ZERO).unwrap(), "\"0\"");
        assert_eq!(serde_json::to_string(&q(125)).unwrap(), "\"0.125\"");
        let parsed: Quantity = serde_json::from_str("\"2.50\"").unwrap();
        assert_eq!(parsed.milli(), 2500);
        assert!(serde_json::from_str::<Quantity>("2").is_err());
        assert!(serde_json::from_str::<Quantity>("1.5").is_err());
        assert!(serde_json::from_str::<Quantity>("null").is_err());
    }

    #[test]
    fn deserialization_errors_never_echo_the_input() {
        let error = serde_json::from_str::<Quantity>("\"hunter2\"").unwrap_err();
        assert!(!error.to_string().contains("hunter2"));
        assert!(error.to_string().contains("invalid quantity"));
        assert!(serde_json::from_str::<Quantity>("\"1.0001\"").is_err());
        assert!(serde_json::from_str::<Quantity>("\"-1\"").is_err());
        assert!(serde_json::from_str::<Quantity>("\"\"").is_err());
    }

    #[test]
    fn quantities_nest_inside_structs_as_strings() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Line {
            qty: Quantity,
        }
        let line = Line { qty: q(2500) };
        let json = serde_json::to_string(&line).unwrap();
        assert_eq!(json, r#"{"qty":"2.5"}"#);
        assert_eq!(serde_json::from_str::<Line>(&json).unwrap(), line);
    }

    #[test]
    fn milli_round_trips_and_zero_is_zero() {
        assert_eq!(q(1234).milli(), 1234);
        assert_eq!(q(-7).milli(), -7);
        assert_eq!(Quantity::ZERO.milli(), 0);
        assert_eq!(Quantity::ZERO, q(0));
    }

    #[test]
    fn whole_and_positive_predicates() {
        assert!(q(2000).is_whole());
        assert!(q(0).is_whole());
        assert!(q(-3000).is_whole());
        assert!(!q(1500).is_whole());
        assert!(!q(1).is_whole());
        assert!(q(1).is_positive());
        assert!(q(2000).is_positive());
        assert!(!q(0).is_positive());
        assert!(!q(-1).is_positive());
    }

    #[test]
    fn checked_math_reports_overflow() {
        assert_eq!(q(1500).checked_add(q(500)), Ok(q(2000)));
        assert_eq!(q(1500).checked_sub(q(500)), Ok(q(1000)));
        assert_eq!(q(500).checked_sub(q(1500)), Ok(q(-1000)));
        assert_eq!(q(i64::MAX).checked_add(q(1)), Err(CoreError::Overflow));
        assert_eq!(q(i64::MIN).checked_sub(q(1)), Err(CoreError::Overflow));
        assert_eq!(q(i64::MAX).checked_add(Quantity::ZERO), Ok(q(i64::MAX)));
    }

    #[test]
    fn quantities_order_and_hash_by_value() {
        assert!(q(1500) > q(1000));
        assert!(q(-1) < Quantity::ZERO);
        assert_eq!(q(3).max(q(5)), q(5));
        let set: HashSet<Quantity> = [q(1), q(1), q(2)].into_iter().collect();
        assert_eq!(set.len(), 2);
    }
}
