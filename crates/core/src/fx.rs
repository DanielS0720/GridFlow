use std::str::FromStr;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::{CoreError, Currency, Money, round_to_minor};

const RATE_DECIMALS: u32 = 6;
const MICRO_ONE: i64 = 1_000_000;

/// Units of target currency per one unit of source currency, scaled by 1_000_000
/// (17.8542 is stored as `17_854_200`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExchangeRate {
    pub micro: i64,
}

impl ExchangeRate {
    /// Builds a rate from its micro-unit representation. Rejects zero and negative rates.
    pub fn from_micro(micro: i64) -> Result<ExchangeRate, CoreError> {
        if micro <= 0 {
            return Err(CoreError::InvalidRate);
        }
        Ok(ExchangeRate { micro })
    }

    /// Parses a plain decimal string such as `"17.85"` with at most six decimals.
    ///
    /// Trailing zeros past the sixth decimal are accepted because they lose nothing
    /// (`"17.8500000"`). Signs, exponents, separators and surrounding whitespace are rejected.
    pub fn parse(text: &str) -> Result<ExchangeRate, CoreError> {
        if !is_plain_decimal(text) {
            return Err(CoreError::InvalidRate);
        }
        let value = Decimal::from_str(text)
            .map_err(|_| CoreError::InvalidRate)?
            .normalize();
        if value.scale() > RATE_DECIMALS {
            return Err(CoreError::InvalidRate);
        }
        let micro = value
            .checked_mul(Decimal::from(MICRO_ONE))
            .and_then(|scaled| scaled.to_i64())
            .ok_or(CoreError::InvalidRate)?;
        ExchangeRate::from_micro(micro)
    }
}

/// Digits with at most one dot that has digits on both sides.
fn is_plain_decimal(text: &str) -> bool {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && fraction.is_none_or(digits)
}

/// Converts `amount` into `target` using `rate`, rounding once, half away from zero.
///
/// The value is `amount.minor * rate / 10^6 * 10^(target minor units - source minor units)`,
/// computed in [`Decimal`]. Converting to the same currency only accepts a rate of exactly one.
pub fn convert(amount: Money, rate: ExchangeRate, target: Currency) -> Result<Money, CoreError> {
    if rate.micro <= 0 {
        return Err(CoreError::InvalidRate);
    }
    if amount.currency == target {
        if rate.micro != MICRO_ONE {
            return Err(CoreError::InvalidRate);
        }
        return Ok(Money::new(amount.minor, target));
    }

    let scaled = Decimal::from(amount.minor)
        .checked_mul(Decimal::from(rate.micro))
        .ok_or(CoreError::Overflow)?;
    let shift = (RATE_DECIMALS + amount.currency.minor_units())
        .checked_sub(target.minor_units())
        .ok_or(CoreError::Overflow)?;
    let factor = Decimal::try_new(1, shift).map_err(|_| CoreError::Overflow)?;
    let value = scaled.checked_mul(factor).ok_or(CoreError::Overflow)?;
    let minor = round_to_minor(value, target.minor_units())?;
    Ok(Money::new(minor, target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreError, Currency, Money};

    fn mxn() -> Currency {
        Currency::parse("MXN").unwrap()
    }

    fn usd(minor: i64) -> Money {
        Money::new(minor, Currency::parse("USD").unwrap())
    }

    fn jpy(minor: i64) -> Money {
        Money::new(minor, Currency::parse("JPY").unwrap())
    }

    #[test]
    fn converts_usd_to_mxn() {
        let r = ExchangeRate::parse("17.85").unwrap();
        assert_eq!(
            convert(usd(50_000), r, mxn()).unwrap(),
            Money::new(892_500, mxn())
        );
    }

    #[test]
    fn rounds_once_half_away_from_zero() {
        assert_eq!(
            convert(usd(1), ExchangeRate::from_micro(17_854_250).unwrap(), mxn())
                .unwrap()
                .minor,
            18
        );
    }

    #[test]
    fn handles_zero_decimal_currencies() {
        assert_eq!(
            convert(jpy(1000), ExchangeRate::parse("0.12").unwrap(), mxn())
                .unwrap()
                .minor,
            12_000
        );
    }

    #[test]
    fn rejects_non_positive_rate() {
        assert!(ExchangeRate::from_micro(0).is_err());
    }

    #[test]
    fn rejects_more_than_six_decimals() {
        assert!(ExchangeRate::parse("17.1234567").is_err());
    }

    #[test]
    fn negative_amounts_convert_symmetrically() {
        let r = ExchangeRate::parse("17.85").unwrap();
        assert_eq!(convert(usd(-50_000), r, mxn()).unwrap().minor, -892_500);
    }

    fn eur(minor: i64) -> Money {
        Money::new(minor, Currency::parse("EUR").unwrap())
    }

    #[test]
    fn parses_whole_and_fractional_rates() {
        assert_eq!(ExchangeRate::parse("17").unwrap().micro, 17_000_000);
        assert_eq!(ExchangeRate::parse("17.8542").unwrap().micro, 17_854_200);
        assert_eq!(ExchangeRate::parse("0.000001").unwrap().micro, 1);
        assert_eq!(ExchangeRate::parse("17.123456").unwrap().micro, 17_123_456);
    }

    #[test]
    fn trailing_zeros_past_six_decimals_lose_nothing() {
        assert_eq!(ExchangeRate::parse("17.8500000").unwrap().micro, 17_850_000);
    }

    #[test]
    fn rejects_malformed_rates() {
        for text in [
            "",
            " ",
            "abc",
            "-1",
            "+1",
            "0",
            "0.000000",
            "1e3",
            " 1",
            "1 ",
            ".5",
            "5.",
            "1_0",
            "1,5",
            "1.2.3",
            "17.0000001",
            "-0.5",
            "9999999999999999",
            "99999999999999999999999999999999",
        ] {
            assert_eq!(
                ExchangeRate::parse(text),
                Err(CoreError::InvalidRate),
                "{text:?}"
            );
        }
    }

    #[test]
    fn from_micro_rejects_negative_and_keeps_positive() {
        assert_eq!(ExchangeRate::from_micro(-1), Err(CoreError::InvalidRate));
        assert_eq!(ExchangeRate::from_micro(1).unwrap().micro, 1);
        assert_eq!(ExchangeRate::from_micro(i64::MAX).unwrap().micro, i64::MAX);
    }

    #[test]
    fn converts_to_a_zero_decimal_currency() {
        let r = ExchangeRate::parse("150.5").unwrap();
        assert_eq!(convert(usd(1000), r, jpy(0).currency).unwrap(), jpy(1505));
        assert_eq!(convert(usd(1), r, jpy(0).currency).unwrap(), jpy(2));
        assert_eq!(convert(usd(-1), r, jpy(0).currency).unwrap(), jpy(-2));
    }

    #[test]
    fn midpoints_round_away_from_zero() {
        let half = ExchangeRate::parse("0.5").unwrap();
        assert_eq!(convert(usd(1), half, mxn()).unwrap().minor, 1);
        assert_eq!(convert(usd(-1), half, mxn()).unwrap().minor, -1);
    }

    #[test]
    fn converts_zero_to_zero() {
        let r = ExchangeRate::parse("17.85").unwrap();
        assert_eq!(convert(usd(0), r, mxn()).unwrap(), Money::new(0, mxn()));
    }

    #[test]
    fn result_carries_the_target_currency() {
        let r = ExchangeRate::parse("1").unwrap();
        assert_eq!(convert(usd(5), r, mxn()).unwrap().currency, mxn());
    }

    #[test]
    fn same_currency_requires_a_rate_of_one() {
        let one = ExchangeRate::from_micro(1_000_000).unwrap();
        let other = ExchangeRate::parse("1.000001").unwrap();
        let usd_cur = usd(0).currency;
        assert_eq!(convert(usd(1234), one, usd_cur).unwrap(), usd(1234));
        assert_eq!(
            convert(usd(1234), other, usd_cur),
            Err(CoreError::InvalidRate)
        );
    }

    #[test]
    fn convert_rejects_non_positive_rates_built_by_hand() {
        for micro in [0, -1, i64::MIN] {
            assert_eq!(
                convert(usd(100), ExchangeRate { micro }, mxn()),
                Err(CoreError::InvalidRate),
                "{micro}"
            );
        }
    }

    #[test]
    fn large_amounts_that_fit_do_not_overflow() {
        let one = ExchangeRate::from_micro(1_000_000).unwrap();
        assert_eq!(
            convert(usd(i64::MAX), one, eur(0).currency).unwrap(),
            eur(i64::MAX)
        );
        assert_eq!(
            convert(jpy(i64::MAX / 100), one, usd(0).currency).unwrap(),
            usd(i64::MAX / 100 * 100)
        );
    }

    #[test]
    fn results_beyond_i64_overflow() {
        let r = ExchangeRate::parse("17.85").unwrap();
        assert_eq!(convert(usd(i64::MAX), r, mxn()), Err(CoreError::Overflow));
        assert_eq!(convert(usd(i64::MIN), r, mxn()), Err(CoreError::Overflow));
    }

    #[test]
    fn intermediate_overflow_is_an_error_not_a_panic() {
        let huge = ExchangeRate::from_micro(i64::MAX).unwrap();
        assert_eq!(
            convert(usd(i64::MAX), huge, mxn()),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            convert(usd(i64::MIN), huge, mxn()),
            Err(CoreError::Overflow)
        );
    }
}
