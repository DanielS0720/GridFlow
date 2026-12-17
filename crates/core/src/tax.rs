use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::{CoreError, Money, round_to_minor};

const BASIS_POINTS_PER_UNIT: u32 = 10_000;

/// How VAT applies to a line.
///
/// `Rate { basis_points: 0 }` (zero-rated) and `Exempt` both yield no tax but are different
/// variants because Mexican VAT reports them separately.
///
/// Serializes as `{"rate":{"basis_points":1600}}` or `"exempt"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxTreatment {
    /// A percentage in basis points: 1600 is 16 %, 800 is 8 %, 0 is zero-rated.
    Rate { basis_points: u32 },
    /// Exempt from VAT.
    Exempt,
}

impl TaxTreatment {
    /// The rate used for the arithmetic. `Exempt` counts as 0. Rejects rates above 100 %.
    fn effective_basis_points(self) -> Result<u32, CoreError> {
        match self {
            TaxTreatment::Rate { basis_points } if basis_points > BASIS_POINTS_PER_UNIT => {
                Err(CoreError::InvalidTaxRate)
            }
            TaxTreatment::Rate { basis_points } => Ok(basis_points),
            TaxTreatment::Exempt => Ok(0),
        }
    }
}

/// A line split into net amount, tax and gross amount, all in the same currency.
///
/// `subtotal + tax == total` always holds exactly. Negative amounts (returns, credit notes)
/// are supported and mirror the positive case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxLine {
    pub subtotal: Money,
    pub tax: Money,
    pub total: Money,
    pub treatment: TaxTreatment,
}

impl TaxLine {
    /// Builds a line from the net amount: `tax = round(subtotal * bp / 10_000)`,
    /// `total = subtotal + tax`, rounded half away from zero.
    pub fn from_subtotal(subtotal: Money, treatment: TaxTreatment) -> Result<TaxLine, CoreError> {
        let basis_points = treatment.effective_basis_points()?;
        let value = Decimal::from(subtotal.minor)
            .checked_mul(Decimal::from(basis_points))
            .and_then(|scaled| scaled.checked_div(Decimal::from(BASIS_POINTS_PER_UNIT)))
            .ok_or(CoreError::Overflow)?;
        let tax = Money::new(
            round_to_minor(value, subtotal.currency.minor_units())?,
            subtotal.currency,
        );
        let total = subtotal.checked_add(tax)?;
        Ok(TaxLine {
            subtotal,
            tax,
            total,
            treatment,
        })
    }

    /// Builds a line from the gross amount: `subtotal = round(total * 10_000 / (10_000 + bp))`,
    /// `tax = total - subtotal`, so the parts always add up to `total`.
    pub fn from_total(total: Money, treatment: TaxTreatment) -> Result<TaxLine, CoreError> {
        let basis_points = treatment.effective_basis_points()?;
        // The quotient is rounded to 28 significant digits before `round_to_minor`. A true
        // value is at least 1 / (2 * 20_000) away from a .5 tie unless it is exactly a tie, so
        // that early rounding can never flip the result.
        let value = Decimal::from(total.minor)
            .checked_mul(Decimal::from(BASIS_POINTS_PER_UNIT))
            .and_then(|scaled| {
                scaled.checked_div(Decimal::from(BASIS_POINTS_PER_UNIT + basis_points))
            })
            .ok_or(CoreError::Overflow)?;
        let subtotal = Money::new(
            round_to_minor(value, total.currency.minor_units())?,
            total.currency,
        );
        let tax = total.checked_sub(subtotal)?;
        Ok(TaxLine {
            subtotal,
            tax,
            total,
            treatment,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Currency;

    const IVA16: TaxTreatment = TaxTreatment::Rate { basis_points: 1600 };
    const IVA8: TaxTreatment = TaxTreatment::Rate { basis_points: 800 };

    fn mxn(minor: i64) -> Money {
        Money::new(minor, Currency::parse("MXN").unwrap())
    }

    #[test]
    fn tax_treatments_serialize_in_snake_case() {
        assert_eq!(
            serde_json::to_string(&IVA16).unwrap(),
            r#"{"rate":{"basis_points":1600}}"#
        );
        assert_eq!(
            serde_json::to_string(&TaxTreatment::Exempt).unwrap(),
            r#""exempt""#
        );
        assert_eq!(
            serde_json::from_str::<TaxTreatment>(r#"{"rate":{"basis_points":800}}"#).unwrap(),
            IVA8
        );
        assert_eq!(
            serde_json::from_str::<TaxTreatment>(r#""exempt""#).unwrap(),
            TaxTreatment::Exempt
        );
        assert!(serde_json::from_str::<TaxTreatment>(r#""Exempt""#).is_err());
        assert!(serde_json::from_str::<TaxTreatment>(r#"{"Rate":{"basis_points":1600}}"#).is_err());
    }

    #[test]
    fn sixteen_percent_from_subtotal() {
        let l = TaxLine::from_subtotal(mxn(100_000), IVA16).unwrap();
        assert_eq!((l.tax.minor, l.total.minor), (16_000, 116_000));
    }

    #[test]
    fn sixteen_percent_from_total() {
        let l = TaxLine::from_total(mxn(116_000), IVA16).unwrap();
        assert_eq!((l.subtotal.minor, l.tax.minor), (100_000, 16_000));
    }

    #[test]
    fn parts_always_sum_to_total() {
        for t in [1, 7, 99, 116_001, 333_333] {
            let l = TaxLine::from_total(mxn(t), IVA16).unwrap();
            assert_eq!(l.subtotal.minor + l.tax.minor, t);
        }
    }

    #[test]
    fn exempt_and_zero_rate_have_no_tax_but_differ() {
        let a = TaxLine::from_subtotal(mxn(500), TaxTreatment::Exempt).unwrap();
        let b = TaxLine::from_subtotal(mxn(500), TaxTreatment::Rate { basis_points: 0 }).unwrap();
        assert_eq!((a.tax.minor, b.tax.minor), (0, 0));
        assert_ne!(a.treatment, b.treatment);
    }

    #[test]
    fn eight_percent_border_rate() {
        assert_eq!(
            TaxLine::from_subtotal(mxn(12_345), IVA8).unwrap().tax.minor,
            988
        ); // 987.6 -> 988
    }

    #[test]
    fn negative_subtotal_mirrors_the_positive_one() {
        let l = TaxLine::from_subtotal(mxn(-100_000), IVA16).unwrap();
        assert_eq!(
            (l.subtotal.minor, l.tax.minor, l.total.minor),
            (-100_000, -16_000, -116_000)
        );
        let tie = TaxLine::from_subtotal(mxn(-12_345), IVA8).unwrap();
        assert_eq!(tie.tax.minor, -988);
    }

    #[test]
    fn negative_total_mirrors_the_positive_one() {
        let l = TaxLine::from_total(mxn(-116_000), IVA16).unwrap();
        assert_eq!((l.subtotal.minor, l.tax.minor), (-100_000, -16_000));
        for t in [-1, -7, -99, -116_001, -333_333] {
            let l = TaxLine::from_total(mxn(t), IVA16).unwrap();
            assert_eq!(l.subtotal.minor + l.tax.minor, t);
            let mirror = TaxLine::from_total(mxn(-t), IVA16).unwrap();
            assert_eq!(mirror.subtotal.minor, -l.subtotal.minor);
            assert_eq!(mirror.tax.minor, -l.tax.minor);
        }
    }

    #[test]
    fn total_is_subtotal_plus_tax_in_both_directions() {
        let a = TaxLine::from_subtotal(mxn(12_345), IVA16).unwrap();
        assert_eq!(a.subtotal.minor + a.tax.minor, a.total.minor);
        let b = TaxLine::from_total(mxn(12_345), IVA16).unwrap();
        assert_eq!(b.subtotal.minor + b.tax.minor, b.total.minor);
        assert_eq!(b.total, mxn(12_345));
    }

    #[test]
    fn exempt_from_total_keeps_the_amount_as_subtotal() {
        let l = TaxLine::from_total(mxn(500), TaxTreatment::Exempt).unwrap();
        assert_eq!((l.subtotal.minor, l.tax.minor), (500, 0));
        assert_eq!(l.treatment, TaxTreatment::Exempt);
    }

    #[test]
    fn all_three_amounts_share_the_input_currency() {
        let eur = Currency::parse("EUR").unwrap();
        let jpy = Currency::parse("JPY").unwrap();
        let a = TaxLine::from_subtotal(Money::new(1_000, eur), IVA16).unwrap();
        assert_eq!(
            (a.subtotal.currency, a.tax.currency, a.total.currency),
            (eur, eur, eur)
        );
        let b = TaxLine::from_total(Money::new(1_160, jpy), IVA16).unwrap();
        assert_eq!(
            (b.subtotal.currency, b.tax.currency, b.total.currency),
            (jpy, jpy, jpy)
        );
        assert_eq!((b.subtotal.minor, b.tax.minor), (1_000, 160));
    }

    #[test]
    fn rates_above_one_hundred_percent_are_rejected() {
        let too_high = TaxTreatment::Rate {
            basis_points: 10_001,
        };
        assert_eq!(
            TaxLine::from_subtotal(mxn(100), too_high),
            Err(CoreError::InvalidTaxRate)
        );
        assert_eq!(
            TaxLine::from_total(mxn(100), too_high),
            Err(CoreError::InvalidTaxRate)
        );
        let max = TaxTreatment::Rate {
            basis_points: 10_000,
        };
        assert_eq!(
            TaxLine::from_subtotal(mxn(100), max).unwrap().tax.minor,
            100
        );
        let half = TaxLine::from_total(mxn(101), max).unwrap();
        let neg_half = TaxLine::from_total(mxn(-101), max).unwrap();
        assert_eq!((neg_half.subtotal.minor, neg_half.tax.minor), (-51, -50));
        assert_eq!((half.subtotal.minor, half.tax.minor), (51, 50));
    }

    #[test]
    fn overflow_is_an_error_not_a_panic() {
        assert_eq!(
            TaxLine::from_subtotal(mxn(i64::MAX), IVA16),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            TaxLine::from_subtotal(mxn(i64::MIN), IVA16),
            Err(CoreError::Overflow)
        );
        assert!(TaxLine::from_total(mxn(i64::MAX), IVA16).is_ok());
        assert!(TaxLine::from_total(mxn(i64::MIN), IVA16).is_ok());
    }
}
