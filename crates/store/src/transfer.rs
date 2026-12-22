//! What moving a business from one engine to another copies (spec §9): every table but the
//! sessions, row by row, in the representation SQLite stores.

use std::cmp::Ordering;

/// Every GridFlow table except `sessions` and `_sqlx_migrations`, in foreign-key order: each
/// table's foreign keys point to a table earlier in the list or to the table itself.
pub const TABLES: &[&str] = &[
    "settings",
    "users",
    "business_profile",
    "business_logo",
    "categories",
    "contacts",
    "money_accounts",
    "products",
    "recipes",
    "recipe_lines",
    "journal_entries",
    "journal_lines",
    "operations",
    "idempotency_keys",
    "operation_lines",
    "inventory_layers",
    "inventory_consumptions",
    "serial_items",
    "serial_movements",
    "open_items",
    "settlements",
    "money_movements",
    "fixed_assets",
    "cost_adjustments",
];

/// The table that is never copied: every user signs in again after a move.
pub const SESSIONS_TABLE: &str = "sessions";

/// How timestamps are written as text: fixed-width UTC with microseconds, so text order is
/// chronological order.
pub const TIMESTAMP_TEXT_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";

/// How dates are written as text.
pub const DATE_TEXT_FORMAT: &str = "%Y-%m-%d";

/// One stored value, as one of SQLite's storage classes. `Real` exists only to be refused: no
/// GridFlow column holds a floating-point number, and one cannot be copied exactly.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    /// What the value is, for an error message: its storage class, and the value itself only
    /// when it is short and not binary.
    pub fn describe(&self) -> String {
        match self {
            Cell::Null => "NULL".to_owned(),
            Cell::Integer(value) => format!("INTEGER {value}"),
            Cell::Real(value) => format!("REAL {value}"),
            Cell::Text(text) if text.chars().count() <= 40 => format!("TEXT {text:?}"),
            Cell::Text(text) => format!("TEXT of {} characters", text.chars().count()),
            Cell::Blob(bytes) => format!("BLOB of {} bytes", bytes.len()),
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Cell::Null => 0,
            Cell::Integer(_) => 1,
            Cell::Real(_) => 2,
            Cell::Text(_) => 3,
            Cell::Blob(_) => 4,
        }
    }

    /// A total order over cells: by storage class, then by value. It only exists to sort rows
    /// the same way on both sides of a comparison.
    pub fn total_cmp(&self, other: &Cell) -> Ordering {
        match (self, other) {
            (Cell::Integer(a), Cell::Integer(b)) => a.cmp(b),
            (Cell::Real(a), Cell::Real(b)) => a.total_cmp(b),
            (Cell::Text(a), Cell::Text(b)) => a.cmp(b),
            (Cell::Blob(a), Cell::Blob(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

/// Compares two rows cell by cell with [`Cell::total_cmp`].
pub fn row_cmp(a: &[Cell], b: &[Cell]) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        let order = left.total_cmp(right);
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// Every row of one table, each with one cell per entry of `columns`.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRows {
    pub table: &'static str,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_listed_once_without_sessions() {
        let mut names = TABLES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TABLES.len());
        assert!(!TABLES.contains(&SESSIONS_TABLE));
        assert!(!TABLES.contains(&"_sqlx_migrations"));
    }

    #[test]
    fn rows_sort_by_every_cell() {
        let mut rows = [
            vec![Cell::Text("b".to_owned()), Cell::Integer(1)],
            vec![Cell::Text("a".to_owned()), Cell::Integer(2)],
            vec![Cell::Null, Cell::Integer(3)],
            vec![Cell::Text("a".to_owned()), Cell::Integer(1)],
        ];
        rows.sort_by(|a, b| row_cmp(a, b));
        assert_eq!(
            rows,
            [
                vec![Cell::Null, Cell::Integer(3)],
                vec![Cell::Text("a".to_owned()), Cell::Integer(1)],
                vec![Cell::Text("a".to_owned()), Cell::Integer(2)],
                vec![Cell::Text("b".to_owned()), Cell::Integer(1)],
            ]
        );
    }

    #[test]
    fn a_description_never_dumps_long_or_binary_values() {
        assert_eq!(Cell::Text("12a".to_owned()).describe(), "TEXT \"12a\"");
        assert_eq!(Cell::Real(1.5).describe(), "REAL 1.5");
        assert_eq!(Cell::Blob(vec![0; 3]).describe(), "BLOB of 3 bytes");
        assert_eq!(
            Cell::Text("x".repeat(41)).describe(),
            "TEXT of 41 characters"
        );
    }
}
