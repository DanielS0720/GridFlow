use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};

use crate::CoreError;

/// Rounds `value`, an amount already expressed in minor units, to a whole number of
/// minor units, with ties rounded away from zero (267.5 -> 268, -267.5 -> -268).
///
/// `_minor_units` is the decimal exponent of the currency being rounded for. It does not
/// change the result because `value` is already scaled to minor units.
///
/// Returns [`CoreError::Overflow`] if the rounded value does not fit in an `i64`.
pub fn round_to_minor(value: Decimal, _minor_units: u32) -> Result<i64, CoreError> {
    value
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
        .ok_or(CoreError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn rounds_half_away_from_zero() {
        assert_eq!(round_to_minor(dec!(267.5), 2).unwrap(), 268);
        assert_eq!(round_to_minor(dec!(-267.5), 2).unwrap(), -268);
        assert_eq!(round_to_minor(dec!(267.49), 2).unwrap(), 267);
    }

    #[test]
    fn rounds_below_the_midpoint_toward_zero() {
        assert_eq!(round_to_minor(dec!(-267.49), 2).unwrap(), -267);
        assert_eq!(round_to_minor(dec!(0.4999), 2).unwrap(), 0);
        assert_eq!(round_to_minor(dec!(-0.4999), 2).unwrap(), 0);
    }

    #[test]
    fn rounds_a_half_away_from_zero_near_zero() {
        assert_eq!(round_to_minor(dec!(0.5), 2).unwrap(), 1);
        assert_eq!(round_to_minor(dec!(-0.5), 2).unwrap(), -1);
    }

    #[test]
    fn leaves_whole_numbers_untouched() {
        assert_eq!(round_to_minor(dec!(0), 2).unwrap(), 0);
        assert_eq!(round_to_minor(dec!(892500), 2).unwrap(), 892_500);
        assert_eq!(round_to_minor(dec!(-1), 0).unwrap(), -1);
    }

    #[test]
    fn exponent_does_not_change_the_result() {
        assert_eq!(round_to_minor(dec!(267.5), 0).unwrap(), 268);
        assert_eq!(round_to_minor(dec!(267.5), 2).unwrap(), 268);
    }

    #[test]
    fn accepts_the_i64_limits() {
        assert_eq!(
            round_to_minor(Decimal::from(i64::MAX), 2).unwrap(),
            i64::MAX
        );
        assert_eq!(
            round_to_minor(Decimal::from(i64::MIN), 2).unwrap(),
            i64::MIN
        );
    }

    #[test]
    fn values_beyond_i64_overflow() {
        assert_eq!(
            round_to_minor(Decimal::from(i64::MAX) + dec!(1), 2),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            round_to_minor(Decimal::from(i64::MIN) - dec!(1), 2),
            Err(CoreError::Overflow)
        );
        assert_eq!(round_to_minor(Decimal::MAX, 2), Err(CoreError::Overflow));
    }

    #[test]
    fn rounding_up_past_the_limit_overflows() {
        assert_eq!(
            round_to_minor(Decimal::from(i64::MAX) + dec!(0.5), 2),
            Err(CoreError::Overflow)
        );
    }
}
