use serde::{Deserialize, Serialize};

use crate::{CoreError, Quantity};

/// What a unit measures. Only units of one dimension convert into each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dimension {
    Mass,
    Volume,
    Count,
}

/// The fixed set of units that convert exactly (spec §18, point 38): kilograms and grams, liters
/// and milliliters, and pieces. Any other unit a product carries is free text that only matches
/// itself.
///
/// Serializes as `"kilogram"`, `"gram"`, `"liter"`, `"milliliter"` or `"piece"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Kilogram,
    Gram,
    Liter,
    Milliliter,
    Piece,
}

impl Unit {
    /// Every unit, big before small within a dimension.
    pub const ALL: &'static [Unit] = &[
        Unit::Kilogram,
        Unit::Gram,
        Unit::Liter,
        Unit::Milliliter,
        Unit::Piece,
    ];

    /// Reads a unit from text, ignoring case and surrounding whitespace. Besides the symbols it
    /// knows the Spanish names and the usual plural abbreviations: `kgs`, `kilo(s)`,
    /// `kilogramo(s)`, `gr(s)`, `gramo(s)`, `lt(s)`, `litro(s)`, `mls`, `mililitro(s)`, `pz`,
    /// `pzas`, `pieza(s)`. Anything else is `None`.
    pub fn parse(text: &str) -> Option<Unit> {
        match fold(text).as_str() {
            "kg" | "kgs" | "kilo" | "kilos" | "kilogramo" | "kilogramos" => Some(Unit::Kilogram),
            "g" | "gr" | "grs" | "gramo" | "gramos" => Some(Unit::Gram),
            "l" | "lt" | "lts" | "litro" | "litros" => Some(Unit::Liter),
            "ml" | "mls" | "mililitro" | "mililitros" => Some(Unit::Milliliter),
            "pza" | "pz" | "pzas" | "pieza" | "piezas" => Some(Unit::Piece),
            _ => None,
        }
    }

    /// The canonical text: `kg`, `g`, `L`, `mL` or `pza`.
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::Kilogram => "kg",
            Unit::Gram => "g",
            Unit::Liter => "L",
            Unit::Milliliter => "mL",
            Unit::Piece => "pza",
        }
    }

    /// What the unit measures.
    pub fn dimension(self) -> Dimension {
        match self {
            Unit::Kilogram | Unit::Gram => Dimension::Mass,
            Unit::Liter | Unit::Milliliter => Dimension::Volume,
            Unit::Piece => Dimension::Count,
        }
    }

    /// How many of the dimension's smallest unit (g, mL, pza) one of this unit holds.
    pub fn factor(self) -> i64 {
        match self {
            Unit::Kilogram | Unit::Liter => 1000,
            Unit::Gram | Unit::Milliliter | Unit::Piece => 1,
        }
    }
}

/// The form two texts are compared in: trimmed and lowercased with Unicode rules, so `"CAJÓN"`
/// and `"cajón"` are the same unit.
fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Converts `quantity` from the unit written `from` into the unit written `to`.
///
/// Two texts that name the same unit (`"kilo"` and `"kg"`, or the same free text such as
/// `"Charola"` and `"charola "`) leave the quantity unchanged. Two known units of one dimension
/// convert by `quantity × factor(from) / factor(to)`, which must be exact in thousandths: a
/// result that would need rounding is [`CoreError::InexactConversion`], never rounded (owner
/// decision D3-A). Everything else, such as kilograms to liters, or a free-text unit to another
/// unit, is [`CoreError::IncompatibleUnits`]. A result that does not fit is
/// [`CoreError::Overflow`].
///
/// Two blank texts count as the same unit, so a caller that takes a unit from a request must
/// refuse a blank one itself.
pub fn convert_quantity(quantity: Quantity, from: &str, to: &str) -> Result<Quantity, CoreError> {
    if fold(from) == fold(to) {
        return Ok(quantity);
    }
    let (Some(from), Some(to)) = (Unit::parse(from), Unit::parse(to)) else {
        return Err(CoreError::IncompatibleUnits);
    };
    if from == to {
        return Ok(quantity);
    }
    if from.dimension() != to.dimension() {
        return Err(CoreError::IncompatibleUnits);
    }
    let scaled = i128::from(quantity.milli()) * i128::from(from.factor());
    let divisor = i128::from(to.factor());
    if scaled % divisor != 0 {
        return Err(CoreError::InexactConversion);
    }
    i64::try_from(scaled / divisor)
        .map(Quantity::from_milli)
        .map_err(|_| CoreError::Overflow)
}

/// The text to store for a unit: the symbol of a known unit (`"Kilos"` becomes `"kg"`), else the
/// trimmed text unchanged.
pub fn normalize_unit(text: &str) -> String {
    match Unit::parse(text) {
        Some(unit) => unit.symbol().to_owned(),
        None => text.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(milli: i64) -> Quantity {
        Quantity::from_milli(milli)
    }

    #[test]
    fn kilos_to_grams_and_back() {
        assert_eq!(convert_quantity(q(500), "kg", "g"), Ok(q(500_000)));
        assert_eq!(convert_quantity(q(1_250_000), "g", "kg"), Ok(q(1250)));
        assert_eq!(convert_quantity(q(2000), "kg", "g"), Ok(q(2_000_000)));
        assert_eq!(convert_quantity(q(0), "g", "kg"), Ok(q(0)));
        assert_eq!(convert_quantity(q(-500), "kg", "g"), Ok(q(-500_000)));
        assert_eq!(convert_quantity(q(-1_250_000), "g", "kg"), Ok(q(-1250)));
    }

    #[test]
    fn liters_to_milliliters() {
        assert_eq!(convert_quantity(q(250), "L", "mL"), Ok(q(250_000)));
        assert_eq!(convert_quantity(q(250_000), "mL", "L"), Ok(q(250)));
        assert_eq!(convert_quantity(q(1000), "l", "ml"), Ok(q(1_000_000)));
    }

    #[test]
    fn aliases_parse() {
        assert_eq!(Unit::parse("Kilos"), Some(Unit::Kilogram));
        assert_eq!(Unit::parse(" gr "), Some(Unit::Gram));
        assert_eq!(Unit::parse("ml"), Some(Unit::Milliliter));
        assert_eq!(Unit::parse("Piezas"), Some(Unit::Piece));
    }

    #[test]
    fn every_alias_and_symbol_parses_to_its_unit() {
        let cases = [
            (
                Unit::Kilogram,
                ["kg", "kgs", "kilo", "kilos", "kilogramo", "kilogramos"].as_slice(),
            ),
            (Unit::Gram, ["g", "gr", "grs", "gramo", "gramos"].as_slice()),
            (
                Unit::Liter,
                ["l", "lt", "lts", "litro", "litros"].as_slice(),
            ),
            (
                Unit::Milliliter,
                ["ml", "mls", "mililitro", "mililitros"].as_slice(),
            ),
            (
                Unit::Piece,
                ["pza", "pz", "pzas", "pieza", "piezas"].as_slice(),
            ),
        ];
        for (unit, aliases) in cases {
            for alias in aliases {
                for text in [
                    alias.to_string(),
                    alias.to_uppercase(),
                    format!("  {alias}\t"),
                ] {
                    assert_eq!(Unit::parse(&text), Some(unit), "{text:?}");
                }
            }
        }
        for unit in Unit::ALL {
            assert_eq!(Unit::parse(unit.symbol()), Some(*unit), "{unit:?}");
        }
    }

    #[test]
    fn unknown_texts_do_not_parse() {
        for text in [
            "",
            " ",
            "charola",
            "kgr",
            "k g",
            "kilo gramo",
            "caja",
            "m",
            "lb",
            "oz",
        ] {
            assert_eq!(Unit::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn symbols_dimensions_and_factors_are_fixed() {
        let table = [
            (Unit::Kilogram, "kg", Dimension::Mass, 1000),
            (Unit::Gram, "g", Dimension::Mass, 1),
            (Unit::Liter, "L", Dimension::Volume, 1000),
            (Unit::Milliliter, "mL", Dimension::Volume, 1),
            (Unit::Piece, "pza", Dimension::Count, 1),
        ];
        assert_eq!(Unit::ALL.len(), table.len());
        for (unit, symbol, dimension, factor) in table {
            assert!(Unit::ALL.contains(&unit));
            assert_eq!(unit.symbol(), symbol);
            assert_eq!(unit.dimension(), dimension);
            assert_eq!(unit.factor(), factor);
        }
    }

    #[test]
    fn units_serialize_as_snake_case() {
        assert_eq!(
            serde_json::to_string(&Unit::Kilogram).unwrap(),
            "\"kilogram\""
        );
        assert_eq!(
            serde_json::to_string(&Unit::Milliliter).unwrap(),
            "\"milliliter\""
        );
        let back: Unit = serde_json::from_str("\"piece\"").unwrap();
        assert_eq!(back, Unit::Piece);
        assert!(serde_json::from_str::<Unit>("\"kg\"").is_err());
    }

    #[test]
    fn same_free_text_unit_passes() {
        assert_eq!(convert_quantity(q(2500), "charola", "Charola"), Ok(q(2500)));
        assert_eq!(
            convert_quantity(q(2500), "  Charola ", "charola"),
            Ok(q(2500))
        );
        assert_eq!(convert_quantity(q(1), "CAJÓN", "cajón"), Ok(q(1)));
        assert_eq!(convert_quantity(q(-7), "caja", "caja"), Ok(q(-7)));
    }

    #[test]
    fn different_free_text_units_are_incompatible() {
        assert_eq!(
            convert_quantity(q(1000), "charola", "caja"),
            Err(CoreError::IncompatibleUnits)
        );
        assert_eq!(
            convert_quantity(q(1000), "cajon", "cajón"),
            Err(CoreError::IncompatibleUnits)
        );
    }

    #[test]
    fn free_text_never_converts_to_a_known_unit() {
        for (from, to) in [("charola", "kg"), ("kg", "charola"), ("pza", "docena")] {
            assert_eq!(
                convert_quantity(q(1000), from, to),
                Err(CoreError::IncompatibleUnits),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn two_texts_for_one_unit_are_the_same_unit() {
        assert_eq!(convert_quantity(q(1500), "kilo", "kg"), Ok(q(1500)));
        assert_eq!(convert_quantity(q(1500), " Kilogramos", "KG"), Ok(q(1500)));
        assert_eq!(convert_quantity(q(1500), "gr", "g"), Ok(q(1500)));
        assert_eq!(convert_quantity(q(1500), "lt", "L"), Ok(q(1500)));
        assert_eq!(convert_quantity(q(1500), "pz", "Piezas"), Ok(q(1500)));
        assert_eq!(convert_quantity(q(1), "kg", "kg"), Ok(q(1)));
    }

    #[test]
    fn mass_to_volume_is_incompatible() {
        for (from, to) in [("kg", "L"), ("g", "mL"), ("L", "g"), ("mL", "kg")] {
            assert_eq!(
                convert_quantity(q(1000), from, to),
                Err(CoreError::IncompatibleUnits),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn piece_to_gram_is_incompatible() {
        for (from, to) in [("pza", "g"), ("g", "pza"), ("pza", "mL"), ("L", "pza")] {
            assert_eq!(
                convert_quantity(q(1000), from, to),
                Err(CoreError::IncompatibleUnits),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn inexact_conversion_is_refused() {
        assert_eq!(
            convert_quantity(q(2500), "g", "kg"),
            Err(CoreError::InexactConversion)
        );
        assert_eq!(
            convert_quantity(q(1), "mL", "L"),
            Err(CoreError::InexactConversion)
        );
        assert_eq!(
            convert_quantity(q(-2500), "g", "kg"),
            Err(CoreError::InexactConversion)
        );
        assert_eq!(convert_quantity(q(2000), "g", "kg"), Ok(q(2)));
        assert_eq!(convert_quantity(q(999_000), "g", "kg"), Ok(q(999)));
        assert_eq!(
            convert_quantity(q(999_001), "g", "kg"),
            Err(CoreError::InexactConversion)
        );
    }

    #[test]
    fn overflow_is_reported() {
        for milli in [i64::MAX, i64::MIN, i64::MAX / 1000 + 1] {
            assert_eq!(
                convert_quantity(q(milli), "kg", "g"),
                Err(CoreError::Overflow),
                "{milli}"
            );
            assert_eq!(
                convert_quantity(q(milli), "L", "mL"),
                Err(CoreError::Overflow),
                "{milli}"
            );
        }
        assert_eq!(
            convert_quantity(q(i64::MAX / 1000), "kg", "g"),
            Ok(q(i64::MAX / 1000 * 1000))
        );
        assert_eq!(convert_quantity(q(i64::MAX), "g", "g"), Ok(q(i64::MAX)));
    }

    #[test]
    fn normalize_unit_writes_the_symbol_or_the_trimmed_text() {
        assert_eq!(normalize_unit("Kilos"), "kg");
        assert_eq!(normalize_unit(" gr "), "g");
        assert_eq!(normalize_unit("LITROS"), "L");
        assert_eq!(normalize_unit("ml"), "mL");
        assert_eq!(normalize_unit("Piezas"), "pza");
        assert_eq!(normalize_unit("  Charola "), "Charola");
        assert_eq!(normalize_unit("CAJÓN"), "CAJÓN");
        assert_eq!(normalize_unit(""), "");
    }
}
