//! Reports (spec §8): the query every report takes, the fixed texts in both languages, number
//! and date formatting, and the builders that turn one store snapshot into core statements.
//! The HTTP shapes live in [`crate::routes::reports`].

use std::collections::HashMap;

use gridflow_core::sankey::{SankeyModel, SankeyNodeId};
use gridflow_core::{DateRange, FiscalCalendar, LineKey, PeriodSpec, TaxRegime};
use gridflow_store::BusinessProfile;
use uuid::Uuid;

pub mod fonts;
pub mod format;
pub mod i18n;
pub mod limit;
pub mod pdf;
pub mod png;
pub mod query;
pub mod svg;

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
    /// Every note, in the order a report lists them.
    pub const ALL: [Note; 5] = [
        Note::IsrEstimate,
        Note::IsrRecordedInformative,
        Note::IsrConfigInvalid,
        Note::UnpostedDepreciation,
        Note::SankeyUnavailable,
    ];

    /// The note whose [`Note::key`] is `key`, if any.
    pub fn from_key(key: &str) -> Option<Note> {
        Note::ALL.into_iter().find(|note| note.key() == key)
    }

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

/// The business's brand colours (spec §8.4), each `#RRGGBB` in upper case. They go on headers,
/// titles, accents and label text only; the colours that carry a meaning (profit, cost, loss)
/// are fixed and never come from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrandColours {
    pub primary: String,
    pub secondary: String,
    pub accent: String,
}

impl Default for BrandColours {
    /// The colours a new installation starts with: `#1F2937`, `#4B5563`, `#1565C0`.
    fn default() -> Self {
        BrandColours {
            primary: "#1F2937".to_owned(),
            secondary: "#4B5563".to_owned(),
            accent: "#1565C0".to_owned(),
        }
    }
}

/// `value` in upper case when it is `#RRGGBB`, otherwise `fallback`.
fn hex_colour(value: &str, fallback: String) -> String {
    let digits = value.strip_prefix('#').unwrap_or_default();
    if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        value.to_ascii_uppercase()
    } else {
        fallback
    }
}

impl BrandColours {
    /// The colours of a stored business profile. The API only stores `#RRGGBB` (Task 15); a
    /// value that is not one anyway (a database edited by hand) falls back to the default
    /// colour, so that it can never break the markup of a report.
    pub fn from_profile(profile: &BusinessProfile) -> BrandColours {
        let default = BrandColours::default();
        BrandColours {
            primary: hex_colour(&profile.brand_primary, default.primary),
            secondary: hex_colour(&profile.brand_secondary, default.secondary),
            accent: hex_colour(&profile.brand_accent, default.accent),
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

/// What a Sankey node of `model` is called: a category's name ("Sin categoría" without one),
/// "Otros (n)" / "Others (n)" with the number of categories folded into it (from
/// [`SankeyModel::groups`]), or the fixed text of the node. The JSON report, the SVG/PNG and the
/// PDF all name nodes through this one function.
pub fn node_label(
    model: &SankeyModel,
    id: SankeyNodeId,
    names: &CategoryNames,
    lang: Lang,
) -> String {
    let label = match id {
        SankeyNodeId::RevenueCategory(category)
        | SankeyNodeId::CostCategory(category)
        | SankeyNodeId::OpexCategory(category) => return category_name(names, category, lang),
        SankeyNodeId::OtherRevenueCategories
        | SankeyNodeId::OtherCostCategories
        | SankeyNodeId::OtherOpexCategories => {
            let count = model
                .groups
                .iter()
                .find(|group| model.nodes.get(group.node).map(|node| node.id) == Some(id))
                .map_or(0, |group| group.members.len());
            return text(lang, Label::OtherCategories).replace("{n}", &count.to_string());
        }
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
    use gridflow_core::sankey::{SankeyGroup, SankeyNode};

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
        let empty = SankeyModel::default();
        assert_eq!(
            node_label(
                &empty,
                SankeyNodeId::RevenueCategory(None),
                &names,
                Lang::En
            ),
            "Uncategorized"
        );
        assert_eq!(
            node_label(
                &empty,
                SankeyNodeId::OpexCategory(Some(id)),
                &names,
                Lang::Es
            ),
            "Ventas"
        );
        assert_eq!(
            node_label(&empty, SankeyNodeId::ProfitBeforeTax, &names, Lang::Es),
            "Utilidad antes de impuestos"
        );
    }

    #[test]
    fn others_labels_count_their_members() {
        let others = SankeyNodeId::OtherOpexCategories;
        let node = |id: SankeyNodeId, value| SankeyNode {
            id,
            kind: id.kind(),
            column: id.column(),
            value,
        };
        let model = SankeyModel {
            nodes: vec![node(SankeyNodeId::OpexCategory(None), 5), node(others, 6)],
            links: Vec::new(),
            groups: vec![SankeyGroup {
                node: 1,
                members: vec![
                    (SankeyNodeId::OpexCategory(Some(Uuid::from_u128(1))), 3),
                    (SankeyNodeId::OpexCategory(Some(Uuid::from_u128(2))), 2),
                    (SankeyNodeId::OpexCategory(Some(Uuid::from_u128(3))), 1),
                ],
            }],
        };
        let names = CategoryNames::new();
        assert_eq!(node_label(&model, others, &names, Lang::Es), "Otros (3)");
        assert_eq!(node_label(&model, others, &names, Lang::En), "Others (3)");
        assert_eq!(
            node_label(&model, SankeyNodeId::OtherCostCategories, &names, Lang::Es),
            "Otros (0)"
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
        assert_eq!(Note::ALL.len(), notes.len());
        assert_eq!(Note::from_key("unknown"), None);
        for (note, key) in notes {
            assert_eq!(note.key(), key);
            assert_eq!(Note::from_key(key), Some(note));
            assert!(!text(Lang::Es, note.label()).is_empty());
        }
    }

    fn profile(primary: &str, secondary: &str, accent: &str) -> BusinessProfile {
        BusinessProfile {
            legal_name: None,
            tax_id: None,
            address: None,
            phone: None,
            email: None,
            website: None,
            brand_primary: primary.to_owned(),
            brand_secondary: secondary.to_owned(),
            brand_accent: accent.to_owned(),
        }
    }

    #[test]
    fn brand_colours_come_from_the_profile() {
        assert_eq!(
            BrandColours::default(),
            BrandColours {
                primary: "#1F2937".to_owned(),
                secondary: "#4B5563".to_owned(),
                accent: "#1565C0".to_owned(),
            }
        );
        assert_eq!(
            BrandColours::from_profile(&profile("#0A1B2C", "#abcdef", "#00FF7F")),
            BrandColours {
                primary: "#0A1B2C".to_owned(),
                secondary: "#ABCDEF".to_owned(),
                accent: "#00FF7F".to_owned(),
            }
        );
        assert_eq!(
            BrandColours::from_profile(&profile("red\"/><script>", "#12345", "")),
            BrandColours::default()
        );
    }
}
