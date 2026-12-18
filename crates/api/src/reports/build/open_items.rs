//! Receivables and payables at a date with their ageing, from one report snapshot.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use gridflow_core::CoreError;
use gridflow_store::{OpenItemAt, OpenItemKind, ReportReader};
use uuid::Uuid;

use super::income::data_error;
use crate::error::ApiError;

/// How long past its due date an open item is on the report's date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bucket {
    /// Due on the report's date or later.
    NotDue,
    D1To30,
    D31To60,
    D61To90,
    Over90,
    /// The item has no due date.
    NoDueDate,
}

impl Bucket {
    /// Every bucket, in the order the report lists them.
    pub const ALL: [Bucket; 6] = [
        Bucket::NotDue,
        Bucket::D1To30,
        Bucket::D31To60,
        Bucket::D61To90,
        Bucket::Over90,
        Bucket::NoDueDate,
    ];

    /// The stable key. Never change an existing value.
    pub fn key(self) -> &'static str {
        match self {
            Bucket::NotDue => "not_due",
            Bucket::D1To30 => "d1_30",
            Bucket::D31To60 => "d31_60",
            Bucket::D61To90 => "d61_90",
            Bucket::Over90 => "over_90",
            Bucket::NoDueDate => "no_due_date",
        }
    }

    fn index(self) -> usize {
        match self {
            Bucket::NotDue => 0,
            Bucket::D1To30 => 1,
            Bucket::D31To60 => 2,
            Bucket::D61To90 => 3,
            Bucket::Over90 => 4,
            Bucket::NoDueDate => 5,
        }
    }
}

/// The bucket of an item due on `due_date`, seen on `as_of`, and its days overdue: `as_of −
/// due_date` in days, 0 when it is not due yet, `None` without a due date. At most 0 days is
/// `not_due`, then 1–30, 31–60, 61–90 and over 90.
pub fn age(as_of: NaiveDate, due_date: Option<NaiveDate>) -> (Bucket, Option<i64>) {
    let Some(due) = due_date else {
        return (Bucket::NoDueDate, None);
    };
    let days = as_of.signed_duration_since(due).num_days();
    let bucket = match days {
        ..=0 => Bucket::NotDue,
        1..=30 => Bucket::D1To30,
        31..=60 => Bucket::D31To60,
        61..=90 => Bucket::D61To90,
        _ => Bucket::Over90,
    };
    (bucket, Some(days.max(0)))
}

/// One open item of the report with its ageing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgedItem {
    pub item: OpenItemAt,
    pub bucket: Bucket,
    pub days_overdue: Option<i64>,
}

/// Base-currency amounts per bucket, in [`Bucket::ALL`] order, and their sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BucketAmounts {
    pub amounts: [i64; 6],
    pub items: [i64; 6],
    pub total: i64,
}

impl BucketAmounts {
    fn add(&mut self, bucket: Bucket, amount: i64) -> Result<(), ApiError> {
        let fail = || data_error("open items ageing", CoreError::Overflow);
        let slot = &mut self.amounts[bucket.index()];
        *slot = slot.checked_add(amount).ok_or_else(fail)?;
        self.items[bucket.index()] += 1;
        self.total = self.total.checked_add(amount).ok_or_else(fail)?;
        Ok(())
    }

    /// The amount of `bucket`.
    pub fn amount(&self, bucket: Bucket) -> i64 {
        self.amounts[bucket.index()]
    }

    /// How many items fall in `bucket`.
    pub fn count(&self, bucket: Bucket) -> i64 {
        self.items[bucket.index()]
    }
}

/// The totals of one contact (`None`: items without a contact).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactTotals {
    pub contact_id: Option<Uuid>,
    pub name: Option<String>,
    pub totals: BucketAmounts,
}

/// The receivables or payables report's figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItems {
    /// In the order of [`ReportReader::open_items_at`]: by due date, those without one last.
    pub items: Vec<AgedItem>,
    pub totals: BucketAmounts,
    /// By the contact's name compared byte by byte, then its id; items without a contact last.
    pub contacts: Vec<ContactTotals>,
}

/// Ages `items` on `as_of` and totals their `outstanding_base` per bucket and per contact. The
/// grouping is sorted here, not in SQL, so the order does not depend on a database collation.
pub fn aged(items: Vec<OpenItemAt>, as_of: NaiveDate) -> Result<OpenItems, ApiError> {
    let mut totals = BucketAmounts::default();
    let mut by_contact: BTreeMap<Option<Uuid>, ContactTotals> = BTreeMap::new();
    let mut aged = Vec::with_capacity(items.len());
    for item in items {
        let (bucket, days_overdue) = age(as_of, item.item.due_date);
        let amount = item.item.outstanding_base;
        totals.add(bucket, amount)?;
        by_contact
            .entry(item.item.contact_id)
            .or_insert_with(|| ContactTotals {
                contact_id: item.item.contact_id,
                name: item.contact_name.clone(),
                totals: BucketAmounts::default(),
            })
            .totals
            .add(bucket, amount)?;
        aged.push(AgedItem {
            item,
            bucket,
            days_overdue,
        });
    }
    let mut contacts: Vec<ContactTotals> = by_contact.into_values().collect();
    contacts.sort_by(|a, b| {
        (
            a.contact_id.is_none(),
            a.name.as_deref().map(str::as_bytes),
            a.contact_id,
        )
            .cmp(&(
                b.contact_id.is_none(),
                b.name.as_deref().map(str::as_bytes),
                b.contact_id,
            ))
    });
    Ok(OpenItems {
        items: aged,
        totals,
        contacts,
    })
}

/// The open items of `kind` with something outstanding at the end of `as_of`
/// ([`ReportReader::open_items_at`]), aged on that date.
pub async fn open_items(
    reader: &mut dyn ReportReader,
    kind: OpenItemKind,
    as_of: NaiveDate,
) -> Result<OpenItems, ApiError> {
    aged(reader.open_items_at(kind, as_of).await?, as_of)
}

#[cfg(test)]
mod tests {
    use gridflow_core::Currency;
    use gridflow_store::OpenItem;

    use super::*;

    fn day(month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, month, day).unwrap()
    }

    #[test]
    fn ageing_bucket_edges() {
        let as_of = day(4, 15);
        let at = |days: i64| age(as_of, Some(as_of - chrono::Duration::days(days)));
        assert_eq!(at(-30), (Bucket::NotDue, Some(0)));
        assert_eq!(at(0), (Bucket::NotDue, Some(0)));
        assert_eq!(at(1), (Bucket::D1To30, Some(1)));
        assert_eq!(at(30), (Bucket::D1To30, Some(30)));
        assert_eq!(at(31), (Bucket::D31To60, Some(31)));
        assert_eq!(at(60), (Bucket::D31To60, Some(60)));
        assert_eq!(at(61), (Bucket::D61To90, Some(61)));
        assert_eq!(at(90), (Bucket::D61To90, Some(90)));
        assert_eq!(at(91), (Bucket::Over90, Some(91)));
        assert_eq!(age(as_of, None), (Bucket::NoDueDate, None));
    }

    fn item(
        id: u128,
        contact: Option<(u128, &str)>,
        due: Option<NaiveDate>,
        base: i64,
    ) -> OpenItemAt {
        OpenItemAt {
            item: OpenItem {
                id: Uuid::from_u128(id),
                operation_id: Uuid::from_u128(id + 100),
                kind: OpenItemKind::Receivable,
                contact_id: contact.map(|(id, _)| Uuid::from_u128(id)),
                currency: Currency::parse("MXN").unwrap(),
                due_date: due,
                original: base,
                outstanding: base,
                outstanding_base: base,
                vat_pending_base: 0,
                active: true,
            },
            document_date: day(1, 1),
            contact_name: contact.map(|(_, name)| name.to_owned()),
        }
    }

    #[test]
    fn totals_per_bucket_and_per_contact_sorted_bytewise() {
        let items = vec![
            item(1, Some((7, "beta")), Some(day(4, 1)), 100),
            item(2, None, None, 50),
            item(3, Some((8, "Zeta")), Some(day(5, 1)), 30),
            item(4, Some((7, "beta")), None, 20),
        ];
        let result = aged(items, day(4, 15)).unwrap();
        assert_eq!(result.totals.total, 200);
        assert_eq!(result.totals.amount(Bucket::D1To30), 100);
        assert_eq!(result.totals.amount(Bucket::NoDueDate), 70);
        assert_eq!(result.totals.count(Bucket::NoDueDate), 2);
        assert_eq!(result.totals.amount(Bucket::NotDue), 30);
        let contacts: Vec<(Option<&str>, i64)> = result
            .contacts
            .iter()
            .map(|c| (c.name.as_deref(), c.totals.total))
            .collect();
        assert_eq!(
            contacts,
            vec![(Some("Zeta"), 30), (Some("beta"), 120), (None, 50)]
        );
        assert_eq!(result.items.len(), 4);
        assert_eq!(result.items[0].days_overdue, Some(14));
    }
}
