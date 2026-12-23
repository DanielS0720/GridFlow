//! The accounting concepts that have a contextual help text (spec §11).
//!
//! The texts live in the `Help` global of `ui/help.slint`, so they are translated like the rest
//! of the UI; a screen places a `HelpButton { topic: "<key>"; }` next to the concept.

/// One concept with a "What is this and how does it affect my numbers?" text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HelpTopic {
    Fifo,
    SpecificIdentification,
    SerialThreshold,
    Shrinkage,
    InventoryAdjustment,
    GrossProfit,
    OperatingProfit,
    NetProfit,
    Margin,
    EstimatedIsr,
    TaxRegime,
    CashBasisVat,
    Receivables,
    Payables,
    ExchangeDifference,
    FixRate,
    FixedAsset,
    Depreciation,
    Opening,
    OpeningCost,
    CancelAndCorrect,
    PeriodClose,
    Comparatives,
    ReadingTheSankey,
    Roles,
    Recipe,
    ProductionOrder,
    UnitsOfMeasure,
    ProductionWaste,
}

impl HelpTopic {
    /// Every topic.
    pub const ALL: [HelpTopic; 29] = [
        HelpTopic::Fifo,
        HelpTopic::SpecificIdentification,
        HelpTopic::SerialThreshold,
        HelpTopic::Shrinkage,
        HelpTopic::InventoryAdjustment,
        HelpTopic::GrossProfit,
        HelpTopic::OperatingProfit,
        HelpTopic::NetProfit,
        HelpTopic::Margin,
        HelpTopic::EstimatedIsr,
        HelpTopic::TaxRegime,
        HelpTopic::CashBasisVat,
        HelpTopic::Receivables,
        HelpTopic::Payables,
        HelpTopic::ExchangeDifference,
        HelpTopic::FixRate,
        HelpTopic::FixedAsset,
        HelpTopic::Depreciation,
        HelpTopic::Opening,
        HelpTopic::OpeningCost,
        HelpTopic::CancelAndCorrect,
        HelpTopic::PeriodClose,
        HelpTopic::Comparatives,
        HelpTopic::ReadingTheSankey,
        HelpTopic::Roles,
        HelpTopic::Recipe,
        HelpTopic::ProductionOrder,
        HelpTopic::UnitsOfMeasure,
        HelpTopic::ProductionWaste,
    ];

    /// The stable name the UI knows the topic by (`Help.title`, `Help.body`, `HelpButton.topic`).
    pub fn key(self) -> &'static str {
        match self {
            HelpTopic::Fifo => "fifo",
            HelpTopic::SpecificIdentification => "specific_identification",
            HelpTopic::SerialThreshold => "serial_threshold",
            HelpTopic::Shrinkage => "shrinkage",
            HelpTopic::InventoryAdjustment => "inventory_adjustment",
            HelpTopic::GrossProfit => "gross_profit",
            HelpTopic::OperatingProfit => "operating_profit",
            HelpTopic::NetProfit => "net_profit",
            HelpTopic::Margin => "margin",
            HelpTopic::EstimatedIsr => "estimated_isr",
            HelpTopic::TaxRegime => "tax_regime",
            HelpTopic::CashBasisVat => "cash_basis_vat",
            HelpTopic::Receivables => "receivables",
            HelpTopic::Payables => "payables",
            HelpTopic::ExchangeDifference => "exchange_difference",
            HelpTopic::FixRate => "fix_rate",
            HelpTopic::FixedAsset => "fixed_asset",
            HelpTopic::Depreciation => "depreciation",
            HelpTopic::Opening => "opening",
            HelpTopic::OpeningCost => "opening_cost",
            HelpTopic::CancelAndCorrect => "cancel_and_correct",
            HelpTopic::PeriodClose => "period_close",
            HelpTopic::Comparatives => "comparatives",
            HelpTopic::ReadingTheSankey => "reading_the_sankey",
            HelpTopic::Roles => "roles",
            HelpTopic::Recipe => "recipe",
            HelpTopic::ProductionOrder => "production_order",
            HelpTopic::UnitsOfMeasure => "units_of_measure",
            HelpTopic::ProductionWaste => "production_waste",
        }
    }
}
