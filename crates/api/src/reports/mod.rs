//! Reports (spec §8): the query every report takes, the fixed texts in both languages, number
//! and date formatting, and the builders that turn one store snapshot into core statements.
//! The HTTP shapes live in [`crate::routes::reports`].

use std::collections::HashMap;

use gridflow_core::sankey::SankeyNodeId;
use gridflow_core::{DateRange, FiscalCalendar, LineKey, PeriodSpec, TaxRegime};
use uuid::Uuid;

pub mod format;
pub mod i18n;
pub mod query;

/// The builders, one per report.
pub mod build {
    pub mod assets;
    pub mod expenses;
    pub mod income;
    pub mod inventory;
    pub mod money;
    pub mod open_items;
    pub mod sales;
    pub mod vat;
}

use i18n::{Label, Lang, text};

/// A remark a report carries, by its stable key. Clients and the PDF show its text from
/// [`Note::label`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Note {
    /// The net profit uses an ISR estimate (owner decision D3-A); see the statement's
    /// `isr_estimate` for the regime.
    IsrEstimate,
    /// With an estimate, the ISR recorded in the period is informative only.
    IsrRecordedInformative,
    /// The stored tax regime breaks its rules, so there is no estimate.
    IsrConfigInvalid,
    /// The depreciation includes months the period close has not posted yet.
    UnpostedDepreciation,
    /// A section total is negative, so the Sankey cannot be drawn.
    SankeyUnavailable,
}

impl Note {
    /// The stable key. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            Note::IsrEstimate => "isr_estimate",
            Note::IsrRecordedInformative => "isr_recorded_informative",
            Note::IsrConfigInvalid => "isr_config_invalid",
            Note::UnpostedDepreciation => "unposted_depreciation",
            Note::SankeyUnavailable => "sankey_unavailable",
        }
    }

    /// The text of the note.
    pub fn label(&self) -> Label {
        match self {
            Note::IsrEstimate => Label::NoteIsrEstimate,
            Note::IsrRecordedInformative => Label::NoteIsrRecordedInformative,
            Note::IsrConfigInvalid => Label::NoteIsrConfigInvalid,
            Note::UnpostedDepreciation => Label::NoteUnpostedDepreciation,
            Note::SankeyUnavailable => Label::NoteSankeyUnavailable,
        }
    }
}

/// The names of the categories by id, which statement lines and Sankey nodes show. They are the
/// user's own names and are never translated.
pub type CategoryNames = HashMap<Uuid, String>;

/// A category's name, or "Sin categoría" / "Uncategorized" without one.
pub fn category_name(names: &CategoryNames, id: Option<Uuid>, lang: Lang) -> String {
    id.and_then(|id| names.get(&id).cloned())
        .unwrap_or_else(|| text(lang, Label::Uncategorized).to_owned())
}

/// What a statement line is called: the category's name, or the fixed text of the line.
pub fn line_label(key: LineKey, names: &CategoryNames, lang: Lang) -> String {
    let label = match key {
        LineKey::Category(id) => return category_name(names, Some(id), lang),
        LineKey::Uncategorized => Label::Uncategorized,
        LineKey::Shrinkage => Label::Shrinkage,
        LineKey::Depreciation => Label::Depreciation,
        LineKey::FxGain => Label::FxGain,
        LineKey::FxLoss => Label::FxLoss,
        LineKey::OtherUncategorized => Label::OtherUncategorized,
    };
    text(lang, label).to_owned()
}

/// What a Sankey node is called: a category's name ("Sin categoría" without one), or the fixed
/// text of the node.
pub fn node_label(id: SankeyNodeId, names: &CategoryNames, lang: Lang) -> String {
    let label = match id {
        SankeyNodeId::RevenueCategory(category)
        | SankeyNodeId::CostCategory(category)
        | SankeyNodeId::OpexCategory(category) => return category_name(names, category, lang),
        SankeyNodeId::Revenue => Label::Revenue,
        SankeyNodeId::OtherIncome => Label::OtherIncome,
        SankeyNodeId::NetLoss => Label::NetLoss,
        SankeyNodeId::CostOfSales => Label::CostOfSales,
        SankeyNodeId::GrossProfit => Label::GrossProfit,
        SankeyNodeId::Shrinkage => Label::Shrinkage,
        SankeyNodeId::OperatingExpenses => Label::OperatingExpenses,
        SankeyNodeId::OperatingProfit => Label::OperatingProfit,
        SankeyNodeId::Depreciation => Label::Depreciation,
        SankeyNodeId::ProfitBeforeTax => Label::ProfitBeforeTax,
        SankeyNodeId::OtherExpenses => Label::OtherExpenses,
        SankeyNodeId::IncomeTax => Label::IncomeTax,
        SankeyNodeId::EstimatedIncomeTax => Label::EstimatedIncomeTax,
        SankeyNodeId::NetProfit => Label::NetProfit,
    };
    text(lang, label).to_owned()
}

/// The name of a tax regime.
pub fn regime_label(regime: TaxRegime) -> Label {
    match regime {
        TaxRegime::None => Label::RegimeNone,
        TaxRegime::ResicoPf => Label::RegimeResicoPf,
        TaxRegime::ActividadEmpresarial => Label::RegimeActividadEmpresarial,
        TaxRegime::PersonaMoralGeneral => Label::RegimePersonaMoralGeneral,
        TaxRegime::Custom => Label::RegimeCustom,
    }
}

/// A short name for a period: `marzo de 2027` / `March 2027`, `T1 2027` / `Q1 2027`, `2027`,
/// with "año fiscal" / "fiscal year" when the fiscal year does not start in January, and the
/// dates in words for a custom range.
pub fn period_label(
    spec: &PeriodSpec,
    calendar: &FiscalCalendar,
    range: DateRange,
    lang: Lang,
) -> String {
    let fiscal = calendar.start_month != 1;
    match (*spec, lang, fiscal) {
        (PeriodSpec::Month { year, month }, Lang::Es, _) => {
            format!("{} de {year}", format::month_name(month, lang))
        }
        (PeriodSpec::Month { year, month }, Lang::En, _) => {
            format!("{} {year}", format::month_name(month, lang))
        }
        (PeriodSpec::Quarter { year, quarter }, Lang::Es, false) => format!("T{quarter} {year}"),
        (PeriodSpec::Quarter { year, quarter }, Lang::En, false) => format!("Q{quarter} {year}"),
        (PeriodSpec::Quarter { year, quarter }, Lang::Es, true) => {
            format!("T{quarter} del año fiscal {year}")
        }
        (PeriodSpec::Quarter { year, quarter }, Lang::En, true) => {
            format!("Q{quarter} of fiscal year {year}")
        }
        (PeriodSpec::Year { year }, _, false) => year.to_string(),
        (PeriodSpec::Year { year }, Lang::Es, true) => format!("Año fiscal {year}"),
        (PeriodSpec::Year { year }, Lang::En, true) => format!("Fiscal year {year}"),
        (PeriodSpec::Custom(_), _, _) => format::range(range, lang),
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn range(from: (i32, u32, u32), to: (i32, u32, u32)) -> DateRange {
        DateRange::new(
            NaiveDate::from_ymd_opt(from.0, from.1, from.2).unwrap(),
            NaiveDate::from_ymd_opt(to.0, to.1, to.2).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn period_labels() {
        let january = FiscalCalendar::new(1).unwrap();
        let april = FiscalCalendar::new(4).unwrap();
        let any = range((2027, 1, 1), (2027, 3, 31));
        let month = PeriodSpec::Month {
            year: 2027,
            month: 3,
        };
        let quarter = PeriodSpec::Quarter {
            year: 2027,
            quarter: 1,
        };
        let year = PeriodSpec::Year { year: 2027 };
        assert_eq!(
            period_label(&month, &january, any, Lang::Es),
            "marzo de 2027"
        );
        assert_eq!(period_label(&month, &april, any, Lang::En), "March 2027");
        assert_eq!(period_label(&quarter, &january, any, Lang::Es), "T1 2027");
        assert_eq!(period_label(&quarter, &january, any, Lang::En), "Q1 2027");
        assert_eq!(
            period_label(&quarter, &april, any, Lang::Es),
            "T1 del año fiscal 2027"
        );
        assert_eq!(
            period_label(&quarter, &april, any, Lang::En),
            "Q1 of fiscal year 2027"
        );
        assert_eq!(period_label(&year, &january, any, Lang::En), "2027");
        assert_eq!(
            period_label(&year, &april, any, Lang::Es),
            "Año fiscal 2027"
        );
        assert_eq!(
            period_label(&PeriodSpec::Custom(any), &january, any, Lang::En),
            "January 1, 2027 to March 31, 2027"
        );
    }

    #[test]
    fn line_and_node_labels() {
        let id = Uuid::from_u128(7);
        let names: CategoryNames = [(id, "Ventas".to_owned())].into_iter().collect();
        assert_eq!(
            line_label(LineKey::Category(id), &names, Lang::En),
            "Ventas"
        );
        assert_eq!(
            line_label(LineKey::OtherUncategorized, &names, Lang::Es),
            "Otros sin categoría"
        );
        assert_eq!(
            line_label(LineKey::Category(Uuid::from_u128(8)), &names, Lang::Es),
            "Sin categoría"
        );
        assert_eq!(
            node_label(SankeyNodeId::RevenueCategory(None), &names, Lang::En),
            "Uncategorized"
        );
        assert_eq!(
            node_label(SankeyNodeId::OpexCategory(Some(id)), &names, Lang::Es),
            "Ventas"
        );
        assert_eq!(
            node_label(SankeyNodeId::ProfitBeforeTax, &names, Lang::Es),
            "Utilidad antes de impuestos"
        );
    }

    #[test]
    fn note_keys_are_stable() {
        let notes = [
            (Note::IsrEstimate, "isr_estimate"),
            (Note::IsrRecordedInformative, "isr_recorded_informative"),
            (Note::IsrConfigInvalid, "isr_config_invalid"),
            (Note::UnpostedDepreciation, "unposted_depreciation"),
            (Note::SankeyUnavailable, "sankey_unavailable"),
        ];
        for (note, key) in notes {
            assert_eq!(note.key(), key);
            assert!(!text(Lang::Es, note.label()).is_empty());
        }
    }
}
