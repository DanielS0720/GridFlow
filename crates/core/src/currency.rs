use serde::{Deserialize, Serialize};

use crate::CoreError;

/// A currency from the built-in ISO 4217 list.
///
/// Serializes as its three-letter code and deserializes through [`Currency::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "&'static str")]
pub struct Currency {
    code: &'static str,
    minor_units: u32,
}

const fn known(code: &'static str, minor_units: u32) -> Currency {
    Currency { code, minor_units }
}

const KNOWN: [Currency; 11] = [
    known("MXN", 2),
    known("USD", 2),
    known("EUR", 2),
    known("CAD", 2),
    known("GBP", 2),
    known("JPY", 0),
    known("COP", 2),
    known("ARS", 2),
    known("CLP", 0),
    known("PEN", 2),
    known("BRL", 2),
];

impl Currency {
    /// Every currency of the built-in list, in its order.
    pub const ALL: &'static [Currency] = &KNOWN;

    /// Looks up a currency by its ISO 4217 code, ignoring ASCII case.
    pub fn parse(code: &str) -> Result<Currency, CoreError> {
        KNOWN
            .iter()
            .find(|known| known.code.eq_ignore_ascii_case(code))
            .copied()
            .ok_or_else(|| CoreError::UnknownCurrency(code.to_owned()))
    }

    /// The upper-case three-letter ISO 4217 code.
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// Number of decimal places between the major unit and the minor unit.
    pub fn minor_units(&self) -> u32 {
        self.minor_units
    }
}

impl TryFrom<String> for Currency {
    type Error = CoreError;

    fn try_from(code: String) -> Result<Self, Self::Error> {
        Currency::parse(&code)
    }
}

impl From<Currency> for &'static str {
    fn from(currency: Currency) -> Self {
        currency.code
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreError;

    #[test]
    fn parses_codes_case_insensitively() {
        assert_eq!(Currency::parse("mxn").unwrap().code(), "MXN");
    }

    #[test]
    fn lists_every_known_currency_once() {
        assert_eq!(Currency::ALL.len(), 11);
        for currency in Currency::ALL {
            assert_eq!(Currency::parse(currency.code()).unwrap(), *currency);
        }
    }

    #[test]
    fn rejects_unknown_codes() {
        assert!(matches!(
            Currency::parse("XXX"),
            Err(CoreError::UnknownCurrency(_))
        ));
    }

    #[test]
    fn unknown_code_error_keeps_the_input() {
        assert_eq!(
            Currency::parse("xyz"),
            Err(CoreError::UnknownCurrency("xyz".to_owned()))
        );
    }

    #[test]
    fn knows_minor_units() {
        assert_eq!(Currency::parse("JPY").unwrap().minor_units(), 0);
        assert_eq!(Currency::parse("USD").unwrap().minor_units(), 2);
    }

    #[test]
    fn only_jpy_and_clp_have_no_minor_units() {
        for code in [
            "MXN", "USD", "EUR", "CAD", "GBP", "JPY", "COP", "ARS", "CLP", "PEN", "BRL",
        ] {
            let expected = if code == "JPY" || code == "CLP" { 0 } else { 2 };
            assert_eq!(
                Currency::parse(code).unwrap().minor_units(),
                expected,
                "{code}"
            );
        }
    }

    #[test]
    fn equal_regardless_of_input_case() {
        assert_eq!(
            Currency::parse("usd").unwrap(),
            Currency::parse("USD").unwrap()
        );
        assert_ne!(
            Currency::parse("USD").unwrap(),
            Currency::parse("MXN").unwrap()
        );
    }

    #[test]
    fn serializes_as_code() {
        assert_eq!(
            serde_json::to_string(&Currency::parse("MXN").unwrap()).unwrap(),
            "\"MXN\""
        );
    }

    #[test]
    fn deserializes_from_code() {
        let currency: Currency = serde_json::from_str("\"jpy\"").unwrap();
        assert_eq!(currency.code(), "JPY");
        assert_eq!(currency.minor_units(), 0);
    }

    #[test]
    fn deserialization_rejects_unknown_codes() {
        assert!(serde_json::from_str::<Currency>("\"XXX\"").is_err());
    }
}
