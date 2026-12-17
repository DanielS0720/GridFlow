use crate::{CoreError, Currency};

/// An amount of money as an integer number of minor units (cents for MXN or USD).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    pub minor: i64,
    pub currency: Currency,
}

impl Money {
    pub const fn new(minor: i64, currency: Currency) -> Money {
        Money { minor, currency }
    }

    /// Adds two amounts of the same currency.
    pub fn checked_add(self, other: Money) -> Result<Money, CoreError> {
        self.same_currency(other)?;
        let minor = self
            .minor
            .checked_add(other.minor)
            .ok_or(CoreError::Overflow)?;
        Ok(Money::new(minor, self.currency))
    }

    /// Subtracts an amount of the same currency.
    pub fn checked_sub(self, other: Money) -> Result<Money, CoreError> {
        self.same_currency(other)?;
        let minor = self
            .minor
            .checked_sub(other.minor)
            .ok_or(CoreError::Overflow)?;
        Ok(Money::new(minor, self.currency))
    }

    /// Flips the sign of the amount.
    pub fn checked_neg(self) -> Result<Money, CoreError> {
        let minor = self.minor.checked_neg().ok_or(CoreError::Overflow)?;
        Ok(Money::new(minor, self.currency))
    }

    pub fn is_zero(&self) -> bool {
        self.minor == 0
    }

    fn same_currency(self, other: Money) -> Result<(), CoreError> {
        if self.currency == other.currency {
            Ok(())
        } else {
            Err(CoreError::CurrencyMismatch {
                left: self.currency,
                right: other.currency,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreError, Currency};

    fn mxn(minor: i64) -> Money {
        Money::new(minor, Currency::parse("MXN").unwrap())
    }

    fn usd(minor: i64) -> Money {
        Money::new(minor, Currency::parse("USD").unwrap())
    }

    #[test]
    fn adds_same_currency() {
        let m = mxn(10).checked_add(mxn(20)).unwrap();
        assert_eq!(m.minor, 30);
    }

    #[test]
    fn rejects_mixed_currency() {
        assert!(matches!(
            mxn(1).checked_add(usd(1)),
            Err(CoreError::CurrencyMismatch { .. })
        ));
    }

    #[test]
    fn mismatch_error_names_both_currencies() {
        assert_eq!(
            mxn(1).checked_add(usd(1)),
            Err(CoreError::CurrencyMismatch {
                left: mxn(0).currency,
                right: usd(0).currency,
            })
        );
    }

    #[test]
    fn overflow_is_an_error_not_a_panic() {
        assert!(matches!(
            mxn(i64::MAX).checked_add(mxn(1)),
            Err(CoreError::Overflow)
        ));
    }

    #[test]
    fn subtracts_same_currency() {
        assert_eq!(mxn(10).checked_sub(mxn(25)).unwrap(), mxn(-15));
    }

    #[test]
    fn subtraction_rejects_mixed_currency() {
        assert!(matches!(
            mxn(1).checked_sub(usd(1)),
            Err(CoreError::CurrencyMismatch { .. })
        ));
    }

    #[test]
    fn subtraction_overflow_is_an_error() {
        assert_eq!(mxn(i64::MIN).checked_sub(mxn(1)), Err(CoreError::Overflow));
    }

    #[test]
    fn negates_and_keeps_currency() {
        assert_eq!(usd(150).checked_neg().unwrap(), usd(-150));
        assert_eq!(usd(-150).checked_neg().unwrap(), usd(150));
    }

    #[test]
    fn negating_the_minimum_overflows() {
        assert_eq!(mxn(i64::MIN).checked_neg(), Err(CoreError::Overflow));
    }

    #[test]
    fn zero_is_zero_in_any_currency() {
        assert!(mxn(0).is_zero());
        assert!(usd(0).is_zero());
        assert!(!mxn(1).is_zero());
        assert!(!mxn(-1).is_zero());
    }
}
