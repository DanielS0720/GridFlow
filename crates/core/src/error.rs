use crate::{Currency, Quantity};

/// Errors produced by the accounting core.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("unknown currency code: {0}")]
    UnknownCurrency(String),
    #[error("currency mismatch: {} vs {}", .left.code(), .right.code())]
    CurrencyMismatch { left: Currency, right: Currency },
    #[error("arithmetic overflow")]
    Overflow,
    #[error("invalid exchange rate")]
    InvalidRate,
    #[error("invalid tax rate")]
    InvalidTaxRate,
    #[error("unbalanced journal entry: debit {debit} != credit {credit}")]
    UnbalancedEntry { debit: i64, credit: i64 },
    #[error("invalid journal line at index {0}")]
    InvalidLine(usize),
    #[error("a journal entry needs at least two lines")]
    TooFewLines,
    #[error("invalid quantity")]
    InvalidQuantity,
    #[error("invalid amount")]
    InvalidAmount,
    #[error("invalid depreciation rate")]
    InvalidDepreciationRate,
    #[error("invalid period")]
    InvalidPeriod,
    #[error("invalid tax regime: {0}")]
    InvalidTaxRegime(&'static str),
    #[error("insufficient stock: {available} available")]
    InsufficientStock { available: Quantity },
    #[error("incompatible units")]
    IncompatibleUnits,
    #[error("inexact unit conversion")]
    InexactConversion,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_offending_values() {
        assert_eq!(
            CoreError::UnknownCurrency("XXX".to_owned()).to_string(),
            "unknown currency code: XXX"
        );
        let left = Currency::parse("MXN").unwrap();
        let right = Currency::parse("USD").unwrap();
        assert_eq!(
            CoreError::CurrencyMismatch { left, right }.to_string(),
            "currency mismatch: MXN vs USD"
        );
        assert_eq!(CoreError::InvalidRate.to_string(), "invalid exchange rate");
        assert_eq!(CoreError::InvalidTaxRate.to_string(), "invalid tax rate");
        assert_eq!(
            CoreError::UnbalancedEntry {
                debit: 100,
                credit: 99
            }
            .to_string(),
            "unbalanced journal entry: debit 100 != credit 99"
        );
        assert_eq!(
            CoreError::InvalidLine(2).to_string(),
            "invalid journal line at index 2"
        );
        assert_eq!(
            CoreError::TooFewLines.to_string(),
            "a journal entry needs at least two lines"
        );
        assert_eq!(CoreError::InvalidQuantity.to_string(), "invalid quantity");
        assert_eq!(CoreError::InvalidAmount.to_string(), "invalid amount");
        assert_eq!(
            CoreError::InvalidDepreciationRate.to_string(),
            "invalid depreciation rate"
        );
        assert_eq!(CoreError::InvalidPeriod.to_string(), "invalid period");
        assert_eq!(
            CoreError::InvalidTaxRegime("custom needs a basis").to_string(),
            "invalid tax regime: custom needs a basis"
        );
        assert_eq!(
            CoreError::InsufficientStock {
                available: Quantity::from_milli(4500)
            }
            .to_string(),
            "insufficient stock: 4.5 available"
        );
        assert_eq!(
            CoreError::IncompatibleUnits.to_string(),
            "incompatible units"
        );
        assert_eq!(
            CoreError::InexactConversion.to_string(),
            "inexact unit conversion"
        );
    }
}
