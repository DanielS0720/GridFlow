#![doc = "GridFlow accounting core."]

mod amount_text;
mod category;
mod currency;
mod depreciation;
mod error;
mod fifo;
mod fx;
mod ledger;
mod money;
mod posting;
mod production;
mod quantity;
mod report;
mod rounding;
pub mod sankey;
mod settle;
mod share;
mod tax;
mod unit;

pub use amount_text::{
    AmountError, Sign, format_amount, format_percent_bp, parse_amount, parse_percent_bp,
};
pub use category::CategoryLevel;
pub use currency::Currency;
pub use depreciation::{
    AssetCategory, depreciation_for, monthly_amount, months_due, projected_depreciation,
};
pub use error::CoreError;
pub use fifo::{Layer, Take, take_fifo};
pub use fx::{ExchangeRate, convert};
pub use ledger::{AccountRef, JournalEntry, JournalLine, SystemAccount};
pub use money::Money;
pub use posting::EntryBuilder;
pub use production::scale_quantity;
pub use quantity::Quantity;
pub use report::{
    AccountTotal, DateRange, FiscalCalendar, IncomeStatement, IsrBasis, IsrConfig, IsrEstimate,
    LineKey, PeriodSpec, RESICO_PF_BRACKETS, Section, StatementLine, TaxRegime, Trend, change_bp,
    estimate_isr, margin_bp, resico_month, trend,
};
pub use rounding::round_to_minor;
pub use settle::{OpenBalance, Settlement, settle, split_paid};
pub use share::{share, share_amount, share_remaining};
pub use tax::{TaxLine, TaxTreatment};
pub use unit::{Dimension, Unit, convert_quantity, normalize_unit};
