//! Rate plausibility: a settlement or transfer whose exchange rate is far from the last one
//! recorded still posts, with a `rate_deviation` warning (owner decisions Q3 and D2-B).
//!
//! The reference is the rate of the newest active operation in the same currency dated on or
//! before the operation ([`StoreTx::latest_rate`](gridflow_store::StoreTx::latest_rate)), so a
//! rate that was itself a mistake becomes the reference for what follows. When there is none, the
//! caller may offer the rate of the document being settled; a transfer has no document and is not
//! checked until some operation in the currency has a rate.

use chrono::NaiveDate;
use gridflow_core::{CoreError, Currency, ExchangeRate, round_to_minor};
use rust_decimal::Decimal;

use crate::error::ApiError;
use crate::ops::{PostingContext, Warning};

/// How far a rate may be from the last recorded one before it is worth a warning, in basis
/// points: 10 %, fixed in the code (owner decision D2).
pub const RATE_WARNING_BP: i64 = 1000;

const MICRO_DECIMALS: u32 = 6;

/// The rate at which `foreign_amount` of `foreign` is worth `base_amount` of `base`, both in
/// minor units: base units per one foreign unit, rounded half away from zero to 6 decimals.
///
/// It never fails for amounts that are out of the ordinary, so that a warning cannot stop an
/// operation: a rate above the largest one stored is the largest, and one below a micro unit is
/// one micro unit. Either is far from any rate recorded, which is what the caller wants to know.
/// Amounts that are not positive are refused.
pub fn implied_rate(
    base_amount: i64,
    base: Currency,
    foreign_amount: i64,
    foreign: Currency,
) -> Result<ExchangeRate, ApiError> {
    if base_amount <= 0 || foreign_amount <= 0 {
        return Err(ApiError::Validation(
            "amounts must be greater than zero to imply a rate".into(),
        ));
    }
    let numerator = Decimal::from(base_amount)
        .checked_mul(pow10(foreign.minor_units() + MICRO_DECIMALS)?)
        .ok_or(CoreError::Overflow)?;
    let denominator = Decimal::from(foreign_amount)
        .checked_mul(pow10(base.minor_units())?)
        .ok_or(CoreError::Overflow)?;
    let micro = numerator
        .checked_div(denominator)
        .ok_or(CoreError::Overflow)?;
    let micro = round_to_minor(micro, 0).unwrap_or(i64::MAX).max(1);
    Ok(ExchangeRate::from_micro(micro)?)
}

fn pow10(exponent: u32) -> Result<Decimal, CoreError> {
    10_i64
        .checked_pow(exponent)
        .map(Decimal::from)
        .ok_or(CoreError::Overflow)
}

/// How far `rate` is from `reference`, in basis points: `|rate - reference| * 10 000 / reference`
/// rounded half away from zero, and at most `i64::MAX`.
pub fn deviation_bp(rate: ExchangeRate, reference: ExchangeRate) -> i64 {
    let difference = Decimal::from(rate.micro.abs_diff(reference.micro));
    let basis_points = difference
        .checked_mul(Decimal::from(10_000))
        .and_then(|scaled| scaled.checked_div(Decimal::from(reference.micro)));
    basis_points
        .and_then(|value| round_to_minor(value, 0).ok())
        .unwrap_or(i64::MAX)
}

/// A `rate_deviation` warning when `rate`, the rate of `currency` on `date`, is more than
/// [`RATE_WARNING_BP`] away from the last recorded rate of `currency` dated on or before `date`,
/// or else from `fallback`. No warning when there is no reference at all.
///
/// Call it before [`PostingContext::record`], so that the operation being posted is not its own
/// reference. The caller adds the warning with [`PostingContext::warn`].
pub async fn rate_warning(
    ctx: &mut PostingContext,
    currency: Currency,
    date: NaiveDate,
    rate: ExchangeRate,
    fallback: Option<ExchangeRate>,
) -> Result<Option<Warning>, ApiError> {
    let recorded = ctx.tx.latest_rate(currency, date).await?;
    let Some(reference) = recorded.or(fallback) else {
        return Ok(None);
    };
    let basis_points = deviation_bp(rate, reference);
    Ok((basis_points > RATE_WARNING_BP)
        .then(|| Warning::rate_deviation(rate, reference, basis_points)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    fn rate(text: &str) -> ExchangeRate {
        ExchangeRate::parse(text).unwrap()
    }

    #[test]
    fn implied_rate_respects_minor_units() {
        let (mxn, usd, jpy) = (currency("MXN"), currency("USD"), currency("JPY"));
        assert_eq!(
            implied_rate(1_700_000, mxn, 100_000, usd).unwrap(),
            rate("17")
        );
        assert_eq!(implied_rate(1_000, mxn, 100, jpy).unwrap(), rate("0.1"));
        assert_eq!(implied_rate(1_000, jpy, 100, mxn).unwrap(), rate("1000"));
        assert_eq!(
            implied_rate(1_700_000, mxn, 1, usd).unwrap(),
            rate("1700000")
        );
    }

    #[test]
    fn implied_rate_rounds_half_away_from_zero_to_six_decimals() {
        let (mxn, usd) = (currency("MXN"), currency("USD"));
        assert_eq!(
            implied_rate(1_000_000, mxn, 59_999, usd).unwrap().micro,
            16_666_944
        );
        assert_eq!(implied_rate(1, mxn, 3, usd).unwrap().micro, 333_333);
        assert_eq!(implied_rate(1, mxn, 6, usd).unwrap().micro, 166_667);
        assert_eq!(implied_rate(1, mxn, 2_000_000, usd).unwrap().micro, 1);
        assert_eq!(implied_rate(3, mxn, 2_000_000, usd).unwrap().micro, 2);
    }

    #[test]
    fn implied_rate_never_fails_on_extreme_amounts() {
        let (mxn, usd) = (currency("MXN"), currency("USD"));
        assert_eq!(implied_rate(1, mxn, i64::MAX, usd).unwrap().micro, 1);
        assert_eq!(implied_rate(i64::MAX, mxn, 1, usd).unwrap().micro, i64::MAX);
    }

    #[test]
    fn implied_rate_needs_positive_amounts() {
        let (mxn, usd) = (currency("MXN"), currency("USD"));
        assert!(implied_rate(0, mxn, 100, usd).is_err());
        assert!(implied_rate(100, mxn, 0, usd).is_err());
        assert!(implied_rate(-100, mxn, 100, usd).is_err());
    }

    #[test]
    fn deviation_bp_examples() {
        assert_eq!(deviation_bp(rate("18"), rate("17")), 588);
        assert_eq!(deviation_bp(rate("1.7"), rate("17")), 9_000);
        assert_eq!(deviation_bp(rate("17"), rate("17")), 0);
        assert_eq!(deviation_bp(rate("20"), rate("17")), 1_765);
        assert_eq!(deviation_bp(rate("18.7"), rate("17")), 1_000);
        assert_eq!(deviation_bp(rate("18.71"), rate("17")), 1_006);
        assert_eq!(deviation_bp(rate("170"), rate("17")), 90_000);
    }

    #[test]
    fn deviation_bp_saturates() {
        let huge = ExchangeRate::from_micro(i64::MAX).unwrap();
        let tiny = ExchangeRate::from_micro(1).unwrap();
        assert_eq!(deviation_bp(huge, tiny), i64::MAX);
        assert_eq!(deviation_bp(tiny, huge), 10_000);
    }
}
