//! Warnings: things worth a look that did not stop an operation.

use gridflow_core::Currency;
use gridflow_store::MoneyAccount;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

/// Something worth a look that did not stop the operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Warning {
    /// `serial_suggested`: the product's unit cost is above the serial-number threshold of the
    /// settings, so tracking it by serial number is suggested (`product_id` is set).
    /// `negative_balance`: the operation left a money account below zero (`money_account_id` is
    /// set); overdrafts exist, so it is recorded anyway.
    #[schema(example = "negative_balance")]
    pub code: String,
    /// What happened, in plain words.
    #[schema(example = "money account Caja is at -50.00 MXN")]
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money_account_id: Option<Uuid>,
}

impl Warning {
    /// `serial_suggested` for the product with id `product_id` and name `name`.
    pub fn serial_suggested(product_id: Uuid, name: &str) -> Self {
        Warning {
            code: "serial_suggested".into(),
            message: format!(
                "product {name} costs more than the serial-number threshold; tracking it by \
                 serial number is suggested"
            ),
            product_id: Some(product_id),
            money_account_id: None,
        }
    }

    /// `negative_balance` for `account`, whose balance in its own currency is `balance` minor
    /// units.
    pub fn negative_balance(account: &MoneyAccount, balance: i64) -> Self {
        Warning {
            code: "negative_balance".into(),
            message: format!(
                "money account {} is at {} {}",
                account.name,
                decimal(balance, account.currency),
                account.currency.code()
            ),
            product_id: None,
            money_account_id: Some(account.id),
        }
    }
}

/// `minor` units of `currency` as a decimal with the currency's number of decimals, computed
/// with integers only: `-5000` MXN is `-50.00`, `-5` JPY is `-5`.
fn decimal(minor: i64, currency: Currency) -> String {
    let digits = currency.minor_units();
    let sign = if minor < 0 { "-" } else { "" };
    let magnitude = minor.unsigned_abs();
    if digits == 0 {
        return format!("{sign}{magnitude}");
    }
    let scale = 10_u64.pow(digits);
    format!(
        "{sign}{}.{:0width$}",
        magnitude / scale,
        magnitude % scale,
        width = digits as usize
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(code: &str) -> Currency {
        Currency::parse(code).unwrap()
    }

    #[test]
    fn amounts_use_the_currency_decimals() {
        assert_eq!(decimal(-5_000, currency("MXN")), "-50.00");
        assert_eq!(decimal(-5, currency("MXN")), "-0.05");
        assert_eq!(decimal(-660_000, currency("USD")), "-6600.00");
        assert_eq!(decimal(0, currency("MXN")), "0.00");
        assert_eq!(decimal(-5, currency("JPY")), "-5");
        assert_eq!(decimal(i64::MIN, currency("MXN")), "-92233720368547758.08");
    }

    #[test]
    fn fields_left_out_are_not_serialized() {
        let id = Uuid::nil();
        let json = serde_json::to_value(Warning::serial_suggested(id, "Press")).unwrap();
        assert_eq!(json["product_id"], id.to_string());
        assert!(json.get("money_account_id").is_none());
    }
}
