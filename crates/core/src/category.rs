use serde::{Deserialize, Serialize};

use crate::SystemAccount;

/// The level of the income statement a category rolls up into (spec §7.4). Every category
/// belongs to exactly one level, and the level decides which system account its amounts post to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CategoryLevel {
    Revenue,
    CostOfSales,
    OperatingExpenses,
    OtherIncome,
    OtherExpenses,
    IncomeTax,
}

impl CategoryLevel {
    /// Every level, in income statement order.
    pub const ALL: &'static [CategoryLevel] = &[
        CategoryLevel::Revenue,
        CategoryLevel::CostOfSales,
        CategoryLevel::OperatingExpenses,
        CategoryLevel::OtherIncome,
        CategoryLevel::OtherExpenses,
        CategoryLevel::IncomeTax,
    ];

    /// The stable snake_case string stored in the database. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            CategoryLevel::Revenue => "revenue",
            CategoryLevel::CostOfSales => "cost_of_sales",
            CategoryLevel::OperatingExpenses => "operating_expenses",
            CategoryLevel::OtherIncome => "other_income",
            CategoryLevel::OtherExpenses => "other_expenses",
            CategoryLevel::IncomeTax => "income_tax",
        }
    }

    /// The inverse of [`CategoryLevel::key`].
    pub fn from_key(key: &str) -> Option<CategoryLevel> {
        CategoryLevel::ALL.iter().copied().find(|l| l.key() == key)
    }

    /// The system account that amounts of this level post to.
    pub fn account(self) -> SystemAccount {
        match self {
            CategoryLevel::Revenue => SystemAccount::Revenue,
            CategoryLevel::CostOfSales => SystemAccount::CostOfSales,
            CategoryLevel::OperatingExpenses => SystemAccount::OperatingExpenses,
            CategoryLevel::OtherIncome => SystemAccount::OtherIncome,
            CategoryLevel::OtherExpenses => SystemAccount::OtherExpenses,
            CategoryLevel::IncomeTax => SystemAccount::IncomeTax,
        }
    }

    /// Whether the level takes expense categories: everything except `Revenue` and
    /// `OtherIncome`.
    pub fn is_expense(self) -> bool {
        !matches!(self, CategoryLevel::Revenue | CategoryLevel::OtherIncome)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn category_level_maps_to_accounts() {
        assert_eq!(CategoryLevel::Revenue.account(), SystemAccount::Revenue);
        assert_eq!(
            CategoryLevel::CostOfSales.account(),
            SystemAccount::CostOfSales
        );
        assert_eq!(
            CategoryLevel::OperatingExpenses.account(),
            SystemAccount::OperatingExpenses
        );
        assert_eq!(
            CategoryLevel::OtherIncome.account(),
            SystemAccount::OtherIncome
        );
        assert_eq!(
            CategoryLevel::OtherExpenses.account(),
            SystemAccount::OtherExpenses
        );
        assert_eq!(CategoryLevel::IncomeTax.account(), SystemAccount::IncomeTax);

        assert_eq!(CategoryLevel::Revenue.key(), "revenue");
        assert_eq!(CategoryLevel::CostOfSales.key(), "cost_of_sales");
        assert_eq!(CategoryLevel::OperatingExpenses.key(), "operating_expenses");
        assert_eq!(CategoryLevel::OtherIncome.key(), "other_income");
        assert_eq!(CategoryLevel::OtherExpenses.key(), "other_expenses");
        assert_eq!(CategoryLevel::IncomeTax.key(), "income_tax");

        assert!(!CategoryLevel::Revenue.is_expense());
        assert!(CategoryLevel::CostOfSales.is_expense());
        assert!(CategoryLevel::OperatingExpenses.is_expense());
        assert!(!CategoryLevel::OtherIncome.is_expense());
        assert!(CategoryLevel::OtherExpenses.is_expense());
        assert!(CategoryLevel::IncomeTax.is_expense());
    }

    #[test]
    fn level_keys_round_trip_and_are_unique() {
        assert_eq!(CategoryLevel::ALL.len(), 6);
        for level in CategoryLevel::ALL {
            assert_eq!(CategoryLevel::from_key(level.key()), Some(*level));
        }
        let keys: HashSet<&str> = CategoryLevel::ALL.iter().map(|l| l.key()).collect();
        assert_eq!(keys.len(), CategoryLevel::ALL.len());
        let accounts: HashSet<SystemAccount> =
            CategoryLevel::ALL.iter().map(|l| l.account()).collect();
        assert_eq!(accounts.len(), CategoryLevel::ALL.len());
    }

    #[test]
    fn unknown_level_keys_are_rejected() {
        assert_eq!(CategoryLevel::from_key("nope"), None);
        assert_eq!(CategoryLevel::from_key(""), None);
        assert_eq!(CategoryLevel::from_key("Revenue"), None);
        assert_eq!(CategoryLevel::from_key("shrinkage"), None);
        assert_eq!(CategoryLevel::from_key("inventory"), None);
    }

    #[test]
    fn level_keys_are_the_account_keys() {
        for level in CategoryLevel::ALL {
            assert_eq!(level.key(), level.account().key());
        }
    }

    #[test]
    fn serde_form_equals_the_key() {
        for level in CategoryLevel::ALL {
            let json = serde_json::to_string(level).unwrap();
            assert_eq!(json, format!("\"{}\"", level.key()));
            let back: CategoryLevel = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *level);
        }
        assert!(serde_json::from_str::<CategoryLevel>("\"OperatingExpenses\"").is_err());
        assert!(serde_json::from_str::<CategoryLevel>("\"inventory\"").is_err());
    }

    fn ensure_listed(level: CategoryLevel) -> usize {
        match level {
            CategoryLevel::Revenue => 0,
            CategoryLevel::CostOfSales => 1,
            CategoryLevel::OperatingExpenses => 2,
            CategoryLevel::OtherIncome => 3,
            CategoryLevel::OtherExpenses => 4,
            CategoryLevel::IncomeTax => 5,
        }
    }

    #[test]
    fn all_lists_every_variant_in_declaration_order() {
        for (position, level) in CategoryLevel::ALL.iter().enumerate() {
            assert_eq!(
                ensure_listed(*level),
                position,
                "{} is out of order",
                level.key()
            );
        }
        let probe = serde_json::from_str::<CategoryLevel>("\"no_such_level\"").unwrap_err();
        let message = probe.to_string();
        let declared: HashSet<&str> = message
            .split_once("expected one of ")
            .expect("serde lists the declared variants")
            .1
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let listed: HashSet<&str> = CategoryLevel::ALL.iter().map(|l| l.key()).collect();
        assert_eq!(declared, listed, "CategoryLevel::ALL misses a variant");
    }
}
