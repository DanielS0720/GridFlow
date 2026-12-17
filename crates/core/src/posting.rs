use chrono::NaiveDate;
use uuid::Uuid;

use crate::{AccountRef, CoreError, JournalEntry, JournalLine};

/// Collects the lines of one journal entry from signed amounts and builds a validated
/// [`JournalEntry`].
///
/// Positive amounts go on the debit side, negative amounts on the credit side, and zero amounts
/// are skipped. Lines keep the order they were added in and lines of the same account are not
/// merged.
#[derive(Debug, Clone)]
pub struct EntryBuilder {
    date: NaiveDate,
    memo: String,
    lines: Vec<JournalLine>,
    overflow: bool,
}

impl EntryBuilder {
    pub fn new(date: NaiveDate, memo: impl Into<String>) -> Self {
        EntryBuilder {
            date,
            memo: memo.into(),
            lines: Vec::new(),
            overflow: false,
        }
    }

    /// Adds a line: `amount > 0` debits `account`, `amount < 0` credits it with `-amount`, and
    /// `amount == 0` adds nothing. An amount that cannot be negated (`i64::MIN`) is remembered
    /// and reported by [`EntryBuilder::build`] as [`CoreError::Overflow`].
    pub fn add(&mut self, account: AccountRef, category: Option<Uuid>, amount: i64) -> &mut Self {
        let (debit, credit) = if amount >= 0 {
            (amount, 0)
        } else if let Some(credit) = amount.checked_neg() {
            (0, credit)
        } else {
            self.overflow = true;
            return self;
        };
        if amount != 0 {
            self.lines.push(JournalLine {
                account,
                debit,
                credit,
                category_id: category,
            });
        }
        self
    }

    /// Builds the entry with a fresh time-ordered id and runs [`JournalEntry::validate`] on it,
    /// so an unbalanced entry or one with fewer than two lines is an error.
    pub fn build(self) -> Result<JournalEntry, CoreError> {
        if self.overflow {
            return Err(CoreError::Overflow);
        }
        JournalEntry::new(self.date, self.memo, self.lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SystemAccount;

    const INVENTORY: AccountRef = AccountRef::System(SystemAccount::Inventory);
    const VAT_IN: AccountRef = AccountRef::System(SystemAccount::VatInputPending);
    const PAYABLE: AccountRef = AccountRef::System(SystemAccount::AccountsPayable);
    const CASH: AccountRef = AccountRef::Money(Uuid::from_u128(7));

    fn d() -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()
    }

    #[test]
    fn builder_puts_signs_on_sides_and_skips_zeros() {
        let mut builder = EntryBuilder::new(d(), "purchase");
        builder
            .add(INVENTORY, None, 100)
            .add(VAT_IN, None, 0)
            .add(PAYABLE, None, -100);
        let entry = builder.build().unwrap();
        assert_eq!(entry.lines.len(), 2);
        assert_eq!(entry.lines[0].account, INVENTORY);
        assert_eq!(entry.lines[0].debit, 100);
        assert_eq!(entry.lines[0].credit, 0);
        assert_eq!(entry.lines[1].account, PAYABLE);
        assert_eq!(entry.lines[1].debit, 0);
        assert_eq!(entry.lines[1].credit, 100);
    }

    #[test]
    fn builder_keeps_order_categories_and_entry_fields() {
        let category = Uuid::from_u128(42);
        let mut builder = EntryBuilder::new(d(), String::from("sale"));
        builder
            .add(CASH, None, 116)
            .add(VAT_IN, None, 0)
            .add(INVENTORY, Some(category), -100)
            .add(PAYABLE, None, -16);
        let entry = builder.build().unwrap();
        assert_eq!(entry.date, d());
        assert_eq!(entry.memo, "sale");
        assert_eq!(entry.reverses, None);
        assert_eq!(entry.id.get_version_num(), 7);
        let accounts: Vec<&AccountRef> = entry.lines.iter().map(|l| &l.account).collect();
        assert_eq!(accounts, [&CASH, &INVENTORY, &PAYABLE]);
        assert_eq!(entry.lines[0].category_id, None);
        assert_eq!(entry.lines[1].category_id, Some(category));
        assert_eq!(entry.lines[2].credit, 16);
    }

    #[test]
    fn builder_does_not_merge_lines_of_the_same_account() {
        let mut builder = EntryBuilder::new(d(), "");
        builder
            .add(INVENTORY, None, 40)
            .add(INVENTORY, None, 60)
            .add(PAYABLE, None, -100);
        assert_eq!(builder.build().unwrap().lines.len(), 3);
    }

    #[test]
    fn builder_gives_every_entry_a_fresh_id() {
        let build = || {
            let mut builder = EntryBuilder::new(d(), "");
            builder.add(CASH, None, 5).add(PAYABLE, None, -5);
            builder.build().unwrap()
        };
        assert_ne!(build().id, build().id);
    }

    #[test]
    fn builder_rejects_unbalanced() {
        let mut builder = EntryBuilder::new(d(), "");
        builder.add(INVENTORY, None, 100).add(PAYABLE, None, -99);
        assert_eq!(
            builder.build(),
            Err(CoreError::UnbalancedEntry {
                debit: 100,
                credit: 99
            })
        );
    }

    #[test]
    fn builder_needs_two_lines_after_skipping_zeros() {
        let mut builder = EntryBuilder::new(d(), "");
        builder
            .add(INVENTORY, None, 0)
            .add(PAYABLE, None, 0)
            .add(CASH, None, 5);
        assert_eq!(builder.build(), Err(CoreError::TooFewLines));
        assert_eq!(
            EntryBuilder::new(d(), "").build(),
            Err(CoreError::TooFewLines)
        );
    }

    #[test]
    fn builder_reports_i64_min_as_overflow() {
        let mut builder = EntryBuilder::new(d(), "");
        builder
            .add(INVENTORY, None, i64::MAX)
            .add(PAYABLE, None, i64::MIN);
        assert_eq!(builder.build(), Err(CoreError::Overflow));
        let mut builder = EntryBuilder::new(d(), "");
        builder
            .add(INVENTORY, None, i64::MAX)
            .add(PAYABLE, None, -i64::MAX);
        assert!(builder.build().is_ok());
    }
}
