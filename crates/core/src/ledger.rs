use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::CoreError;

/// The fixed internal chart of accounts (spec §7.8).
///
/// Cash and bank accounts are user-created and live in [`AccountRef::Money`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemAccount {
    Inventory,
    AccountsReceivable,
    AccountsPayable,
    VatOutputPending,
    VatOutputCollected,
    VatInputPending,
    VatInputPaid,
    FixedAssets,
    AccumulatedDepreciation,
    OwnerEquity,
    OpeningBalanceEquity,
    Revenue,
    CostOfSales,
    Shrinkage,
    OperatingExpenses,
    Depreciation,
    OtherIncome,
    OtherExpenses,
    FxGain,
    FxLoss,
    IncomeTax,
}

impl SystemAccount {
    /// Every system account, in chart order.
    pub const ALL: &'static [SystemAccount] = &[
        SystemAccount::Inventory,
        SystemAccount::AccountsReceivable,
        SystemAccount::AccountsPayable,
        SystemAccount::VatOutputPending,
        SystemAccount::VatOutputCollected,
        SystemAccount::VatInputPending,
        SystemAccount::VatInputPaid,
        SystemAccount::FixedAssets,
        SystemAccount::AccumulatedDepreciation,
        SystemAccount::OwnerEquity,
        SystemAccount::OpeningBalanceEquity,
        SystemAccount::Revenue,
        SystemAccount::CostOfSales,
        SystemAccount::Shrinkage,
        SystemAccount::OperatingExpenses,
        SystemAccount::Depreciation,
        SystemAccount::OtherIncome,
        SystemAccount::OtherExpenses,
        SystemAccount::FxGain,
        SystemAccount::FxLoss,
        SystemAccount::IncomeTax,
    ];

    /// The stable snake_case string stored in the database. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            SystemAccount::Inventory => "inventory",
            SystemAccount::AccountsReceivable => "accounts_receivable",
            SystemAccount::AccountsPayable => "accounts_payable",
            SystemAccount::VatOutputPending => "vat_output_pending",
            SystemAccount::VatOutputCollected => "vat_output_collected",
            SystemAccount::VatInputPending => "vat_input_pending",
            SystemAccount::VatInputPaid => "vat_input_paid",
            SystemAccount::FixedAssets => "fixed_assets",
            SystemAccount::AccumulatedDepreciation => "accumulated_depreciation",
            SystemAccount::OwnerEquity => "owner_equity",
            SystemAccount::OpeningBalanceEquity => "opening_balance_equity",
            SystemAccount::Revenue => "revenue",
            SystemAccount::CostOfSales => "cost_of_sales",
            SystemAccount::Shrinkage => "shrinkage",
            SystemAccount::OperatingExpenses => "operating_expenses",
            SystemAccount::Depreciation => "depreciation",
            SystemAccount::OtherIncome => "other_income",
            SystemAccount::OtherExpenses => "other_expenses",
            SystemAccount::FxGain => "fx_gain",
            SystemAccount::FxLoss => "fx_loss",
            SystemAccount::IncomeTax => "income_tax",
        }
    }

    /// The inverse of [`SystemAccount::key`].
    pub fn from_key(key: &str) -> Option<SystemAccount> {
        SystemAccount::ALL.iter().copied().find(|a| a.key() == key)
    }
}

/// The account a journal line posts to. Serializes as `{"system":"revenue"}` or
/// `{"money":"<uuid>"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountRef {
    System(SystemAccount),
    /// A user-created cash or bank account.
    Money(Uuid),
}

/// One side of a journal entry. Exactly one of `debit` and `credit` is positive.
///
/// Amounts are in the installation's base currency, in minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalLine {
    pub account: AccountRef,
    pub debit: i64,
    pub credit: i64,
    pub category_id: Option<Uuid>,
}

/// A balanced double-entry journal entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: Uuid,
    pub date: NaiveDate,
    pub memo: String,
    pub reverses: Option<Uuid>,
    pub lines: Vec<JournalLine>,
}

impl JournalEntry {
    /// Builds an entry with a fresh time-ordered id after validating it with
    /// [`JournalEntry::validate`].
    pub fn new(
        date: NaiveDate,
        memo: String,
        lines: Vec<JournalLine>,
    ) -> Result<JournalEntry, CoreError> {
        let entry = JournalEntry {
            id: Uuid::now_v7(),
            date,
            memo,
            reverses: None,
            lines,
        };
        entry.validate()?;
        Ok(entry)
    }

    /// Checks the double-entry rules. The fields are public and the type is deserializable, so
    /// an entry can exist without going through [`JournalEntry::new`]; stores call this before
    /// they write.
    ///
    /// Checks run in this order: at least two lines ([`CoreError::TooFewLines`]); every line has
    /// exactly one positive side and no negative side ([`CoreError::InvalidLine`] with the
    /// 0-based line position); the sums fit in `i64` ([`CoreError::Overflow`]); total debit
    /// equals total credit ([`CoreError::UnbalancedEntry`]).
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.lines.len() < 2 {
            return Err(CoreError::TooFewLines);
        }
        for (index, line) in self.lines.iter().enumerate() {
            let one_sided =
                line.debit >= 0 && line.credit >= 0 && (line.debit > 0) != (line.credit > 0);
            if !one_sided {
                return Err(CoreError::InvalidLine(index));
            }
        }
        let mut debit = 0_i64;
        let mut credit = 0_i64;
        for line in &self.lines {
            debit = debit.checked_add(line.debit).ok_or(CoreError::Overflow)?;
            credit = credit.checked_add(line.credit).ok_or(CoreError::Overflow)?;
        }
        if debit != credit {
            return Err(CoreError::UnbalancedEntry { debit, credit });
        }
        Ok(())
    }

    /// The entry that cancels this one: same lines in the same order with debit and credit
    /// swapped, a new id, `reverses` pointing at this entry and the memo `Reversal of {id}`.
    pub fn reversal(&self, date: NaiveDate) -> JournalEntry {
        JournalEntry {
            id: Uuid::now_v7(),
            date,
            memo: format!("Reversal of {}", self.id),
            reverses: Some(self.id),
            lines: self
                .lines
                .iter()
                .map(|line| JournalLine {
                    account: line.account.clone(),
                    debit: line.credit,
                    credit: line.debit,
                    category_id: line.category_id,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const CASH: AccountRef = AccountRef::Money(Uuid::from_u128(1));
    const REV: AccountRef = AccountRef::System(SystemAccount::Revenue);
    const VAT_OUT: AccountRef = AccountRef::System(SystemAccount::VatOutputPending);

    fn d() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 16).unwrap()
    }

    fn dr(account: AccountRef, amount: i64) -> JournalLine {
        JournalLine {
            account,
            debit: amount,
            credit: 0,
            category_id: None,
        }
    }

    fn cr(account: AccountRef, amount: i64) -> JournalLine {
        JournalLine {
            account,
            debit: 0,
            credit: amount,
            category_id: None,
        }
    }

    fn sample() -> JournalEntry {
        JournalEntry::new(
            d(),
            "sale".into(),
            vec![dr(CASH, 116_000), cr(REV, 100_000), cr(VAT_OUT, 16_000)],
        )
        .unwrap()
    }

    #[test]
    fn accepts_balanced_entry() {
        assert!(
            JournalEntry::new(
                d(),
                "sale".into(),
                vec![dr(CASH, 116_000), cr(REV, 100_000), cr(VAT_OUT, 16_000)]
            )
            .is_ok()
        );
    }

    #[test]
    fn new_entry_keeps_its_inputs_and_gets_a_fresh_id() {
        let lines = vec![dr(CASH, 100), cr(REV, 100)];
        let a = JournalEntry::new(d(), "sale".into(), lines.clone()).unwrap();
        let b = JournalEntry::new(d(), "sale".into(), lines.clone()).unwrap();
        assert_eq!(a.date, d());
        assert_eq!(a.memo, "sale");
        assert_eq!(a.reverses, None);
        assert_eq!(a.lines, lines);
        assert_ne!(a.id, b.id);
        assert_eq!(a.id.get_version_num(), 7);
    }

    #[test]
    fn rejects_unbalanced_entry() {
        assert!(matches!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, 100), cr(REV, 99)]),
            Err(CoreError::UnbalancedEntry {
                debit: 100,
                credit: 99
            })
        ));
    }

    #[test]
    fn rejects_line_with_both_sides() {
        let both = JournalLine {
            account: CASH,
            debit: 5,
            credit: 5,
            category_id: None,
        };
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![both, cr(REV, 5)]),
            Err(CoreError::InvalidLine(0))
        );
    }

    #[test]
    fn rejects_zero_and_negative_lines() {
        let zero = JournalLine {
            account: CASH,
            debit: 0,
            credit: 0,
            category_id: None,
        };
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![zero, cr(REV, 5)]),
            Err(CoreError::InvalidLine(0))
        );
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, -5), cr(REV, -5)]),
            Err(CoreError::InvalidLine(0))
        );
        let negative_credit = JournalLine {
            account: REV,
            debit: 0,
            credit: -5,
            category_id: None,
        };
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, 5), negative_credit]),
            Err(CoreError::InvalidLine(1))
        );
        let negative_with_positive_other_side = JournalLine {
            account: REV,
            debit: -5,
            credit: 10,
            category_id: None,
        };
        assert_eq!(
            JournalEntry::new(
                d(),
                "".into(),
                vec![dr(CASH, 5), negative_with_positive_other_side]
            ),
            Err(CoreError::InvalidLine(1))
        );
    }

    #[test]
    fn invalid_line_reports_its_zero_based_position() {
        let zero = JournalLine {
            account: VAT_OUT,
            debit: 0,
            credit: 0,
            category_id: None,
        };
        assert_eq!(
            JournalEntry::new(
                d(),
                "".into(),
                vec![dr(CASH, 100), cr(REV, 100), zero.clone(), zero]
            ),
            Err(CoreError::InvalidLine(2))
        );
    }

    #[test]
    fn rejects_single_line() {
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, 5)]),
            Err(CoreError::TooFewLines)
        );
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![]),
            Err(CoreError::TooFewLines)
        );
    }

    #[test]
    fn too_few_lines_wins_over_an_invalid_line() {
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, 0)]),
            Err(CoreError::TooFewLines)
        );
    }

    #[test]
    fn invalid_line_wins_over_imbalance() {
        assert_eq!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, 100), cr(REV, 0)]),
            Err(CoreError::InvalidLine(1))
        );
    }

    #[test]
    fn sums_that_overflow_are_an_error_not_a_panic() {
        assert_eq!(
            JournalEntry::new(
                d(),
                "".into(),
                vec![dr(CASH, i64::MAX), dr(REV, 1), cr(VAT_OUT, i64::MAX)]
            ),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            JournalEntry::new(
                d(),
                "".into(),
                vec![dr(CASH, i64::MAX), cr(REV, i64::MAX), cr(VAT_OUT, 1)]
            ),
            Err(CoreError::Overflow)
        );
        assert!(
            JournalEntry::new(d(), "".into(), vec![dr(CASH, i64::MAX), cr(REV, i64::MAX)]).is_ok()
        );
    }

    #[test]
    fn reversal_swaps_sides_and_links() {
        let e = sample();
        let r = e.reversal(d());
        assert_eq!(r.reverses, Some(e.id));
        assert_ne!(r.id, e.id);
        assert_eq!(r.lines[0].credit, e.lines[0].debit);
    }

    #[test]
    fn reversal_mirrors_every_line_in_order() {
        let category = Uuid::from_u128(42);
        let e = JournalEntry::new(
            d(),
            "sale".into(),
            vec![
                dr(CASH, 116_000),
                JournalLine {
                    category_id: Some(category),
                    ..cr(REV, 100_000)
                },
                cr(VAT_OUT, 16_000),
            ],
        )
        .unwrap();
        let later = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let r = e.reversal(later);
        assert_eq!(r.date, later);
        assert_eq!(r.memo, format!("Reversal of {}", e.id));
        assert_eq!(r.lines.len(), e.lines.len());
        for (original, mirrored) in e.lines.iter().zip(&r.lines) {
            assert_eq!(mirrored.account, original.account);
            assert_eq!(mirrored.debit, original.credit);
            assert_eq!(mirrored.credit, original.debit);
            assert_eq!(mirrored.category_id, original.category_id);
        }
        assert_eq!(r.lines[1].category_id, Some(category));
        assert_eq!(e.reverses, None);
    }

    #[test]
    fn reversal_is_itself_a_valid_entry() {
        let e = sample();
        let r = e.reversal(d());
        let rebuilt = JournalEntry::new(r.date, r.memo.clone(), r.lines.clone()).unwrap();
        assert_eq!(rebuilt.lines, r.lines);
        let back = r.reversal(d());
        assert_eq!(back.reverses, Some(r.id));
        assert_eq!(back.lines, e.lines);
    }

    #[test]
    fn account_keys_round_trip() {
        for a in SystemAccount::ALL {
            assert_eq!(SystemAccount::from_key(a.key()), Some(*a));
        }
    }

    #[test]
    fn account_keys_are_unique_and_the_chart_is_complete() {
        assert_eq!(SystemAccount::ALL.len(), 21);
        let keys: HashSet<&str> = SystemAccount::ALL.iter().map(|a| a.key()).collect();
        assert_eq!(keys.len(), SystemAccount::ALL.len());
        let variants: HashSet<SystemAccount> = SystemAccount::ALL.iter().copied().collect();
        assert_eq!(variants.len(), SystemAccount::ALL.len());
    }

    fn ensure_listed(a: SystemAccount) -> usize {
        match a {
            SystemAccount::Inventory => 0,
            SystemAccount::AccountsReceivable => 1,
            SystemAccount::AccountsPayable => 2,
            SystemAccount::VatOutputPending => 3,
            SystemAccount::VatOutputCollected => 4,
            SystemAccount::VatInputPending => 5,
            SystemAccount::VatInputPaid => 6,
            SystemAccount::FixedAssets => 7,
            SystemAccount::AccumulatedDepreciation => 8,
            SystemAccount::OwnerEquity => 9,
            SystemAccount::OpeningBalanceEquity => 10,
            SystemAccount::Revenue => 11,
            SystemAccount::CostOfSales => 12,
            SystemAccount::Shrinkage => 13,
            SystemAccount::OperatingExpenses => 14,
            SystemAccount::Depreciation => 15,
            SystemAccount::OtherIncome => 16,
            SystemAccount::OtherExpenses => 17,
            SystemAccount::FxGain => 18,
            SystemAccount::FxLoss => 19,
            SystemAccount::IncomeTax => 20,
        }
    }

    #[test]
    fn all_lists_every_variant_in_chart_order() {
        for (position, a) in SystemAccount::ALL.iter().enumerate() {
            assert_eq!(ensure_listed(*a), position, "{} is out of order", a.key());
        }
        let probe = serde_json::from_str::<SystemAccount>("\"no_such_account\"").unwrap_err();
        let message = probe.to_string();
        let declared: HashSet<&str> = message
            .split_once("expected one of ")
            .expect("serde lists the declared variants")
            .1
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let listed: HashSet<&str> = SystemAccount::ALL.iter().map(|a| a.key()).collect();
        assert_eq!(declared, listed, "SystemAccount::ALL misses a variant");
    }

    #[test]
    fn serde_form_equals_the_database_key() {
        for a in SystemAccount::ALL {
            assert_eq!(
                serde_json::to_string(a).unwrap(),
                format!("\"{}\"", a.key())
            );
            let back: SystemAccount = serde_json::from_str(&format!("\"{}\"", a.key())).unwrap();
            assert_eq!(back, *a);
        }
    }

    #[test]
    fn account_keys_are_stable_snake_case() {
        assert_eq!(SystemAccount::Inventory.key(), "inventory");
        assert_eq!(
            SystemAccount::AccountsReceivable.key(),
            "accounts_receivable"
        );
        assert_eq!(SystemAccount::VatOutputPending.key(), "vat_output_pending");
        assert_eq!(SystemAccount::FxGain.key(), "fx_gain");
        assert_eq!(SystemAccount::IncomeTax.key(), "income_tax");
        for a in SystemAccount::ALL {
            assert!(
                a.key().chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{} is not snake_case",
                a.key()
            );
        }
    }

    #[test]
    fn unknown_account_keys_are_rejected() {
        assert_eq!(SystemAccount::from_key("nope"), None);
        assert_eq!(SystemAccount::from_key(""), None);
        assert_eq!(SystemAccount::from_key("Revenue"), None);
    }

    #[test]
    fn validate_accepts_a_balanced_entry_built_without_new() {
        let entry = JournalEntry {
            id: Uuid::from_u128(1),
            date: d(),
            memo: String::new(),
            reverses: None,
            lines: vec![dr(CASH, 100), cr(REV, 100)],
        };
        assert_eq!(entry.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_entries_that_skip_new() {
        let entry = |lines| JournalEntry {
            id: Uuid::from_u128(1),
            date: d(),
            memo: String::new(),
            reverses: None,
            lines,
        };
        assert_eq!(
            entry(vec![dr(CASH, 100), cr(REV, 99)]).validate(),
            Err(CoreError::UnbalancedEntry {
                debit: 100,
                credit: 99
            })
        );
        assert_eq!(
            entry(vec![dr(CASH, 100)]).validate(),
            Err(CoreError::TooFewLines)
        );
        assert_eq!(
            entry(vec![dr(CASH, 0), cr(REV, 0)]).validate(),
            Err(CoreError::InvalidLine(0))
        );
        assert_eq!(
            entry(vec![dr(CASH, -5), cr(REV, -5)]).validate(),
            Err(CoreError::InvalidLine(0))
        );
    }

    #[test]
    fn a_deserialized_unbalanced_entry_fails_validation() {
        let json = format!(
            r#"{{"id":"{}","date":"2026-12-16","memo":"","reverses":null,"lines":[
                {{"account":{{"money":"{}"}},"debit":100,"credit":0,"category_id":null}},
                {{"account":{{"system":"revenue"}},"debit":0,"credit":99,"category_id":null}}
            ]}}"#,
            Uuid::from_u128(1),
            Uuid::from_u128(2)
        );
        let entry: JournalEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(
            entry.validate(),
            Err(CoreError::UnbalancedEntry {
                debit: 100,
                credit: 99
            })
        );
    }

    #[test]
    fn account_refs_serialize_in_snake_case() {
        assert_eq!(
            serde_json::to_string(&AccountRef::System(SystemAccount::Revenue)).unwrap(),
            r#"{"system":"revenue"}"#
        );
        let id = Uuid::from_u128(0xC0FFEE);
        assert_eq!(
            serde_json::to_string(&AccountRef::Money(id)).unwrap(),
            format!(r#"{{"money":"{id}"}}"#)
        );
        let system: AccountRef =
            serde_json::from_str(r#"{"system":"vat_output_pending"}"#).unwrap();
        assert_eq!(system, AccountRef::System(SystemAccount::VatOutputPending));
        let money: AccountRef = serde_json::from_str(&format!(r#"{{"money":"{id}"}}"#)).unwrap();
        assert_eq!(money, AccountRef::Money(id));
        assert!(serde_json::from_str::<AccountRef>(r#"{"System":"revenue"}"#).is_err());
    }

    #[test]
    fn entries_survive_a_serde_round_trip() {
        let e = sample().reversal(d());
        let json = serde_json::to_string(&e).unwrap();
        let back: JournalEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }
}
