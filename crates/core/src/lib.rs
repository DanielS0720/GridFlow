#![doc = "GridFlow accounting core."]

mod category;
mod currency;
mod error;
mod fx;
mod ledger;
mod money;
mod quantity;
mod rounding;
mod share;
mod tax;

pub use category::CategoryLevel;
pub use currency::Currency;
pub use error::CoreError;
pub use fx::{ExchangeRate, convert};
pub use ledger::{AccountRef, JournalEntry, JournalLine, SystemAccount};
pub use money::Money;
pub use quantity::Quantity;
pub use rounding::round_to_minor;
pub use share::{share, share_amount, share_remaining};
pub use tax::{TaxLine, TaxTreatment};
