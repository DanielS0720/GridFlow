//! Outside sources of exchange rates.
//!
//! A source only suggests a rate (spec §7.2): operations always take the `rate` the client sends.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::ExchangeRate;
use thiserror::Error;

mod banxico;

pub use banxico::{BanxicoFix, DEFAULT_BANXICO_URL, install_crypto_provider};

/// Why a source could not give a rate.
///
/// The messages are fixed text: they never carry the source's credentials, URL or answer, so an
/// error can be logged as it is.
#[derive(Debug, Error)]
pub enum FxError {
    /// The source cannot be set up from its configuration.
    #[error("the exchange-rate source is not configured correctly: {0}")]
    Config(&'static str),
    /// The request did not complete: `timeout`, `connection` or `request`.
    #[error("the request to the exchange-rate source failed ({0})")]
    Transport(&'static str),
    /// The source answered with a status other than success.
    #[error("the exchange-rate source answered with HTTP status {0}")]
    Status(u16),
    /// The source answered with a body that is not what it documents.
    #[error("the exchange-rate source answered with an unreadable body")]
    Malformed,
}

/// Somewhere to ask for the exchange rate of a currency on a day.
#[async_trait]
pub trait FxSource: Send + Sync {
    /// The USD to MXN rate the source published on `on_or_before`, or on the last day before it
    /// that has one (a weekend or a holiday has none), with that day. `None` when the source has
    /// nothing published in the window it looks at.
    async fn usd_fix(
        &self,
        on_or_before: NaiveDate,
    ) -> Result<Option<(NaiveDate, ExchangeRate)>, FxError>;
}
