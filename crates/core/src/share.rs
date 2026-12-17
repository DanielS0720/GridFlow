use rust_decimal::Decimal;

use crate::{CoreError, Quantity, round_to_minor};

/// `total * part / whole` in [`Decimal`], rounded once, half away from zero. The caller has
/// already checked that `0 <= part <= whole` and `whole > 0`.
fn prorate(total: i64, part: i64, whole: i64) -> Result<i64, CoreError> {
    if part == whole {
        return Ok(total);
    }
    let numerator = Decimal::from(total)
        .checked_mul(Decimal::from(part))
        .ok_or(CoreError::Overflow)?;
    let value = numerator
        .checked_div(Decimal::from(whole))
        .ok_or(CoreError::Overflow)?;
    round_to_minor(value, 0)
}

/// The part of `total` that `part` out of `whole` represents: `total * part / whole`, rounded
/// half away from zero. `total` is an amount in minor units.
///
/// `part == whole` returns `total` untouched. `part > whole`, `whole <= 0` and `part < 0` are
/// [`CoreError::InvalidQuantity`]; an intermediate product that does not fit in a [`Decimal`] is
/// [`CoreError::Overflow`].
pub fn share(total: i64, part: Quantity, whole: Quantity) -> Result<i64, CoreError> {
    if whole.milli() <= 0 || part.milli() < 0 || part > whole {
        return Err(CoreError::InvalidQuantity);
    }
    prorate(total, part.milli(), whole.milli())
}

/// The amount for `part` when `whole` is being used up across several takes, so that the takes
/// add up to `total` exactly. `taken_qty` and `taken_amount` are what earlier takes already
/// used. The take that finishes the whole (`taken_qty + part == whole`) gets `total -
/// taken_amount`; any other take gets [`share`]`(total, part, whole)`.
///
/// `whole <= 0`, a negative `taken_qty` or `part`, and a take that would go past `whole` are
/// [`CoreError::InvalidQuantity`]; arithmetic that does not fit is [`CoreError::Overflow`].
pub fn share_remaining(
    total: i64,
    whole: Quantity,
    taken_qty: Quantity,
    taken_amount: i64,
    part: Quantity,
) -> Result<i64, CoreError> {
    if whole.milli() <= 0 || taken_qty.milli() < 0 || part.milli() < 0 {
        return Err(CoreError::InvalidQuantity);
    }
    let taken_after = taken_qty.checked_add(part)?;
    if taken_after > whole {
        return Err(CoreError::InvalidQuantity);
    }
    if taken_after == whole {
        return total.checked_sub(taken_amount).ok_or(CoreError::Overflow);
    }
    share(total, part, whole)
}

/// [`share`] over money amounts: `total * part / whole`, rounded half away from zero, where
/// `part` and `whole` are amounts in the same currency.
///
/// `part == whole` returns `total` untouched. Anything but `0 < part <= whole` is
/// [`CoreError::InvalidAmount`]; an intermediate product that does not fit in a [`Decimal`] is
/// [`CoreError::Overflow`].
pub fn share_amount(total: i64, part: i64, whole: i64) -> Result<i64, CoreError> {
    if part <= 0 || part > whole {
        return Err(CoreError::InvalidAmount);
    }
    prorate(total, part, whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(milli: i64) -> Quantity {
        Quantity::from_milli(milli)
    }

    fn exact(total: i64, part: i64, whole: i64) -> i64 {
        let numerator = i128::from(total) * i128::from(part);
        let whole = i128::from(whole);
        let away = if (numerator % whole).abs() * 2 >= whole {
            numerator.signum()
        } else {
            0
        };
        i64::try_from(numerator / whole + away).unwrap()
    }

    #[test]
    fn share_amount_matches_exact_integer_math_on_large_values() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state >> 1
        };
        for _ in 0..20_000 {
            let sign = if next() % 2 == 0 { 1 } else { -1 };
            let total = i64::try_from(next()).unwrap() * sign;
            let whole = i64::try_from(next() % 8_000_000_000).unwrap() + 1;
            let part = i64::try_from(next()).unwrap() % whole + 1;
            assert_eq!(
                share_amount(total, part, whole).unwrap(),
                exact(total, part, whole),
                "{total} * {part} / {whole}"
            );
        }
    }

    fn units(whole: i64) -> Quantity {
        Quantity::from_milli(whole * 1000)
    }

    #[test]
    fn share_rounds_half_away_and_gives_exact_total_on_last_part() {
        assert_eq!(share(100, units(1), units(3)).unwrap(), 33);
        assert_eq!(share(200, units(1), units(3)).unwrap(), 67);
        assert_eq!(share(5, units(1), units(2)).unwrap(), 3);
        assert_eq!(share(-5, units(1), units(2)).unwrap(), -3);
        assert_eq!(share(100, units(3), units(3)).unwrap(), 100);
    }

    #[test]
    fn share_rounds_below_and_above_the_midpoint() {
        assert_eq!(share(1, units(1), units(2)).unwrap(), 1);
        assert_eq!(share(3, units(1), units(2)).unwrap(), 2);
        assert_eq!(share(-1, units(1), units(2)).unwrap(), -1);
        assert_eq!(share(-3, units(1), units(2)).unwrap(), -2);
        assert_eq!(share(-100, units(1), units(3)).unwrap(), -33);
        assert_eq!(share(-200, units(1), units(3)).unwrap(), -67);
    }

    #[test]
    fn share_handles_fractional_quantities_and_zero_parts() {
        assert_eq!(share(1000, q(750), q(2500)).unwrap(), 300);
        assert_eq!(share(1000, q(1), q(1000)).unwrap(), 1);
        assert_eq!(share(100, Quantity::ZERO, units(3)).unwrap(), 0);
        assert_eq!(share(0, units(1), units(3)).unwrap(), 0);
    }

    #[test]
    fn share_returns_the_total_untouched_when_the_part_is_the_whole() {
        assert_eq!(share(i64::MAX, q(2500), q(2500)).unwrap(), i64::MAX);
        assert_eq!(share(i64::MIN, q(1), q(1)).unwrap(), i64::MIN);
        assert_eq!(share(-7, units(3), units(3)).unwrap(), -7);
    }

    #[test]
    fn share_rejects_parts_outside_the_whole() {
        assert_eq!(
            share(100, units(4), units(3)),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(share(100, q(-1), units(3)), Err(CoreError::InvalidQuantity));
        assert_eq!(
            share(100, units(1), Quantity::ZERO),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            share(100, Quantity::ZERO, Quantity::ZERO),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(share(100, units(1), q(-3)), Err(CoreError::InvalidQuantity));
        assert_eq!(share(100, q(-3), q(-3)), Err(CoreError::InvalidQuantity));
    }

    #[test]
    fn share_stays_exact_at_the_i64_limits() {
        assert_eq!(
            share(i64::MAX, units(1), units(2)).unwrap(),
            4_611_686_018_427_387_904
        );
        assert_eq!(
            share(i64::MIN, units(1), units(2)).unwrap(),
            -4_611_686_018_427_387_904
        );
        assert_eq!(
            share(i64::MAX, units(2), units(4)).unwrap(),
            4_611_686_018_427_387_904
        );
    }

    #[test]
    fn share_overflow_is_an_error_not_a_panic() {
        assert_eq!(
            share(i64::MAX, q(i64::MAX - 1), q(i64::MAX)),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            share(i64::MIN, q(i64::MAX - 1), q(i64::MAX)),
            Err(CoreError::Overflow)
        );
    }

    #[test]
    fn share_remaining_never_leaks_cents() {
        let whole = units(3);
        let one = units(1);
        let first = share_remaining(100, whole, Quantity::ZERO, 0, one).unwrap();
        let second = share_remaining(100, whole, units(1), first, one).unwrap();
        let third = share_remaining(100, whole, units(2), first + second, one).unwrap();
        assert_eq!((first, second, third), (33, 33, 34));
        assert_eq!(first + second + third, 100);
    }

    #[test]
    fn share_remaining_takes_everything_left_in_one_go() {
        assert_eq!(
            share_remaining(100, units(3), Quantity::ZERO, 0, units(3)).unwrap(),
            100
        );
        assert_eq!(
            share_remaining(100, units(3), units(1), 33, units(2)).unwrap(),
            67
        );
        assert_eq!(
            share_remaining(-100, units(3), units(1), -33, units(2)).unwrap(),
            -67
        );
    }

    #[test]
    fn share_remaining_splits_always_add_up_to_the_total() {
        for total in [1, 7, 100, 1001, 99_999, -1001] {
            for parts in [1_i64, 2, 3, 7, 11] {
                let whole = units(parts);
                let mut taken_qty = Quantity::ZERO;
                let mut taken_amount = 0_i64;
                for _ in 0..parts {
                    let amount =
                        share_remaining(total, whole, taken_qty, taken_amount, units(1)).unwrap();
                    taken_amount += amount;
                    taken_qty = taken_qty.checked_add(units(1)).unwrap();
                }
                assert_eq!(taken_amount, total, "total {total} in {parts} parts");
            }
        }
    }

    #[test]
    fn share_remaining_prorates_uneven_takes() {
        let amount = share_remaining(1000, q(2500), Quantity::ZERO, 0, q(750)).unwrap();
        assert_eq!(amount, 300);
        let rest = share_remaining(1000, q(2500), q(750), amount, q(1750)).unwrap();
        assert_eq!(rest, 700);
    }

    #[test]
    fn share_remaining_rejects_taking_more_than_the_whole() {
        assert_eq!(
            share_remaining(100, units(3), units(2), 67, units(2)),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            share_remaining(100, units(3), Quantity::ZERO, 0, units(4)),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            share_remaining(100, units(3), q(-1), 0, units(1)),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            share_remaining(100, Quantity::ZERO, Quantity::ZERO, 0, Quantity::ZERO),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            share_remaining(100, units(3), Quantity::ZERO, 0, q(-1)),
            Err(CoreError::InvalidQuantity)
        );
    }

    #[test]
    fn share_remaining_overflow_is_an_error_not_a_panic() {
        assert_eq!(
            share_remaining(100, q(i64::MAX), q(i64::MAX), 0, q(1)),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            share_remaining(i64::MIN, units(3), units(2), 1, units(1)),
            Err(CoreError::Overflow)
        );
    }

    #[test]
    fn share_amount_matches_share() {
        assert_eq!(share_amount(100, 1, 3).unwrap(), 33);
        assert_eq!(share_amount(100, 3, 3).unwrap(), 100);
        assert_eq!(share_amount(100, 0, 3), Err(CoreError::InvalidAmount));
        assert_eq!(share_amount(100, 4, 3), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn share_amount_agrees_with_share_over_the_same_numbers() {
        for total in [-1001, -5, 0, 5, 100, 27_586, 200_000] {
            for whole in [1_i64, 2, 3, 7, 11_600] {
                for part in [1_i64, 2, whole / 2 + 1, whole] {
                    if !(1..=whole).contains(&part) {
                        continue;
                    }
                    assert_eq!(
                        share_amount(total, part, whole).unwrap(),
                        share(total, q(part), q(whole)).unwrap(),
                        "{total} * {part} / {whole}"
                    );
                }
            }
        }
    }

    #[test]
    fn share_amount_prorates_settlement_numbers() {
        assert_eq!(share_amount(200_000, 5800, 11_600).unwrap(), 100_000);
        assert_eq!(share_amount(27_586, 5800, 11_600).unwrap(), 13_793);
        assert_eq!(share_amount(-100, 1, 3).unwrap(), -33);
        assert_eq!(share_amount(5, 1, 2).unwrap(), 3);
        assert_eq!(share_amount(-5, 1, 2).unwrap(), -3);
    }

    #[test]
    fn share_amount_rejects_non_positive_and_oversized_parts() {
        assert_eq!(share_amount(100, -1, 3), Err(CoreError::InvalidAmount));
        assert_eq!(share_amount(100, 1, 0), Err(CoreError::InvalidAmount));
        assert_eq!(share_amount(100, 1, -3), Err(CoreError::InvalidAmount));
        assert_eq!(share_amount(100, 0, 0), Err(CoreError::InvalidAmount));
        assert_eq!(share_amount(100, -3, -3), Err(CoreError::InvalidAmount));
        assert_eq!(
            share_amount(100, i64::MAX, i64::MAX - 1),
            Err(CoreError::InvalidAmount)
        );
    }

    #[test]
    fn share_amount_returns_the_total_untouched_when_the_part_is_the_whole() {
        assert_eq!(
            share_amount(i64::MAX, i64::MAX, i64::MAX).unwrap(),
            i64::MAX
        );
        assert_eq!(share_amount(i64::MIN, 5, 5).unwrap(), i64::MIN);
    }

    #[test]
    fn share_amount_overflow_is_an_error_not_a_panic() {
        assert_eq!(
            share_amount(i64::MAX, i64::MAX - 1, i64::MAX),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            share_amount(i64::MIN, i64::MAX - 1, i64::MAX),
            Err(CoreError::Overflow)
        );
    }
}
