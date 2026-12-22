use rust_decimal::Decimal;

use crate::{CoreError, Quantity, round_to_minor};

/// The quantity of one recipe input needed for `output` units of the finished product, when the
/// recipe uses `per_yield` of it for every `yield_qty` units: `per_yield × output / yield_qty`.
///
/// The math is in thousandths with [`rust_decimal::Decimal`] and rounds once, half away from
/// zero. All three arguments must be positive, and so must the result: an input that scales down
/// to nothing is [`CoreError::InvalidQuantity`] (the caller should use a smaller unit), not a
/// silent zero. A result that does not fit is [`CoreError::Overflow`].
pub fn scale_quantity(
    per_yield: Quantity,
    yield_qty: Quantity,
    output: Quantity,
) -> Result<Quantity, CoreError> {
    if !per_yield.is_positive() || !yield_qty.is_positive() || !output.is_positive() {
        return Err(CoreError::InvalidQuantity);
    }
    let value = Decimal::from(per_yield.milli())
        .checked_mul(Decimal::from(output.milli()))
        .and_then(|product| product.checked_div(Decimal::from(yield_qty.milli())))
        .ok_or(CoreError::Overflow)?;
    let milli = round_to_minor(value, 0)?;
    if milli == 0 {
        return Err(CoreError::InvalidQuantity);
    }
    Ok(Quantity::from_milli(milli))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str) -> Quantity {
        Quantity::parse(text).unwrap()
    }

    #[test]
    fn scale_recipe() {
        assert_eq!(scale_quantity(q("0.5"), q("2"), q("10")), Ok(q("2.5")));
        assert_eq!(scale_quantity(q("6"), q("2"), q("5")), Ok(q("15")));
        assert_eq!(
            scale_quantity(q("0.001"), q("3"), q("1")),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(scale_quantity(q("1"), q("3"), q("1")), Ok(q("0.333")));
        assert_eq!(scale_quantity(q("2"), q("3"), q("1")), Ok(q("0.667")));
    }

    #[test]
    fn scaling_by_the_yield_gives_the_recipe_line_back() {
        assert_eq!(scale_quantity(q("0.375"), q("8"), q("8")), Ok(q("0.375")));
        assert_eq!(scale_quantity(q("250"), q("1"), q("1")), Ok(q("250")));
    }

    #[test]
    fn midpoints_round_away_from_zero() {
        assert_eq!(scale_quantity(q("0.001"), q("2"), q("1")), Ok(q("0.001")));
        assert_eq!(scale_quantity(q("0.003"), q("2"), q("1")), Ok(q("0.002")));
        assert_eq!(scale_quantity(q("0.003"), q("4"), q("1")), Ok(q("0.001")));
    }

    #[test]
    fn a_result_that_rounds_to_zero_is_refused() {
        assert_eq!(
            scale_quantity(q("0.001"), q("3"), q("1")),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(
            scale_quantity(q("0.001"), q("1000"), q("1")),
            Err(CoreError::InvalidQuantity)
        );
    }

    #[test]
    fn non_positive_arguments_are_invalid() {
        let one = q("1");
        let negative = Quantity::from_milli(-1000);
        for (per_yield, yield_qty, output) in [
            (Quantity::ZERO, one, one),
            (one, Quantity::ZERO, one),
            (one, one, Quantity::ZERO),
            (negative, one, one),
            (one, negative, one),
            (one, one, negative),
        ] {
            assert_eq!(
                scale_quantity(per_yield, yield_qty, output),
                Err(CoreError::InvalidQuantity)
            );
        }
    }

    #[test]
    fn overflow_is_reported() {
        let max = Quantity::from_milli(i64::MAX);
        assert_eq!(
            scale_quantity(max, q("1"), q("2")),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            scale_quantity(q("1000000000000"), q("1"), q("2")),
            Ok(q("2000000000000"))
        );
        assert_eq!(
            scale_quantity(max, q("0.001"), max),
            Err(CoreError::Overflow)
        );
    }
}
