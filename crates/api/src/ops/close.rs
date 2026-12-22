//! Period close (spec §7.7): the owner closes a month, which posts the depreciation due and then
//! forbids every later operation dated on or before it.
//!
//! A close is cumulative (closing March closes every earlier month) and there is no reopening in
//! Phase 2.

use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use gridflow_store::Store;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::asset::post_depreciation;
use crate::ops::document::invalid;
use crate::ops::{Actor, PostingContext};

/// What a period close did.
pub struct PeriodClose {
    /// The new last day of the closed periods.
    pub closed_through: NaiveDate,
    /// The `depreciation` operations it posted: by asset in the order the assets were bought, and
    /// within an asset by month, oldest first.
    pub depreciation_ids: Vec<Uuid>,
}

/// Checks the date a close asks for against the settings it is about to change.
///
/// `through` must be the last day of a month (`422`), not after `today` (`422`: a period cannot be
/// closed before its last day, and a typo in the year would close decades irreversibly), after the
/// last closed period (`422`) and, when an opening balance is active, not before the opening's
/// date: the books start there, so an earlier month has nothing to close (`422`).
fn check_through(
    through: NaiveDate,
    today: NaiveDate,
    closed_through: Option<NaiveDate>,
    opening_date: Option<NaiveDate>,
) -> Result<(), ApiError> {
    if through.succ_opt().is_none_or(|next| next.day() != 1) {
        return invalid("through must be the last day of a month");
    }
    if through > today {
        return invalid("a period cannot be closed before its last day");
    }
    if closed_through.is_some_and(|closed| through <= closed) {
        return invalid("through must be after the last closed period");
    }
    if opening_date.is_some_and(|opening| through < opening) {
        return invalid("through must not be before the opening balance");
    }
    Ok(())
}

/// Closes every period through the month end `through`, which must not be after `today`: validate
/// → begin with the settings locked for change → check `through` against the locked settings →
/// post the depreciation every active fixed asset still needs through `through`
/// ([`post_depreciation`]) → store the new `closed_through` → commit. All of it is one
/// transaction, so a close either happens whole or leaves the store unchanged.
///
/// The settings lock is what makes the close safe against concurrent postings: every posting holds
/// the settings row until it ends, so the close waits for the ones in flight, which are then part
/// of the closed period, and the ones that start after it read the new `closed_through` and are
/// refused with `409 period_closed`. The depreciation months it posts are still open while it
/// runs, because `closed_through` is only stored at the end.
///
/// A close is not an operation, so `actor` carries no idempotency key: none would be stored.
pub async fn close_period(
    store: &Arc<dyn Store>,
    actor: Actor,
    through: NaiveDate,
    today: NaiveDate,
) -> Result<PeriodClose, ApiError> {
    check_through(through, today, None, None)?;
    let mut ctx = PostingContext::begin_locked(store, actor).await?;
    check_through(
        through,
        today,
        ctx.settings.closed_through,
        ctx.opening_date(),
    )?;

    let mut assets = ctx.tx.active_fixed_assets_for_update().await?;
    let mut depreciation_ids = Vec::new();
    for asset in &mut assets {
        let posted = post_depreciation(&mut ctx, asset, through).await?;
        depreciation_ids.extend(posted.iter().map(|detail| detail.operation.id));
    }
    ctx.tx.set_closed_through(through).await?;
    ctx.tx.commit().await?;
    Ok(PeriodClose {
        closed_through: through,
        depreciation_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn check(
        through: NaiveDate,
        closed_through: Option<NaiveDate>,
        opening_date: Option<NaiveDate>,
    ) -> Result<(), ApiError> {
        check_through(through, day(2030, 1, 15), closed_through, opening_date)
    }

    fn is_invalid(result: Result<(), ApiError>) -> bool {
        matches!(result, Err(ApiError::Validation(_)))
    }

    #[test]
    fn through_must_be_a_month_end() {
        for through in [
            day(2027, 3, 31),
            day(2027, 4, 30),
            day(2027, 2, 28),
            day(2028, 2, 29),
            day(2027, 12, 31),
        ] {
            assert!(check(through, None, None).is_ok(), "{through}");
        }
        for through in [
            day(2027, 3, 30),
            day(2027, 3, 1),
            day(2027, 2, 27),
            day(2028, 2, 28),
            day(2027, 12, 30),
            day(2027, 1, 1),
        ] {
            assert!(is_invalid(check(through, None, None)), "{through}");
        }
        assert!(is_invalid(check(NaiveDate::MAX, None, None)));
    }

    #[test]
    fn through_must_not_be_after_today() {
        let today = day(2027, 3, 15);
        for through in [day(2027, 2, 28), day(2026, 12, 31), day(2020, 1, 31)] {
            assert!(
                check_through(through, today, None, None).is_ok(),
                "{through}"
            );
        }
        for through in [
            day(2027, 3, 31),
            day(2027, 4, 30),
            day(2072, 3, 31),
            day(9999, 12, 31),
        ] {
            assert!(
                is_invalid(check_through(through, today, None, None)),
                "{through}"
            );
        }
        let last_day = day(2027, 3, 31);
        assert!(check_through(last_day, last_day, None, None).is_ok());
        assert!(is_invalid(check_through(
            last_day,
            last_day.pred_opt().unwrap(),
            None,
            None
        )));
    }

    #[test]
    fn through_must_be_after_the_last_closed_period() {
        let closed = Some(day(2027, 3, 31));
        assert!(check(day(2027, 4, 30), closed, None).is_ok());
        assert!(check(day(2028, 3, 31), closed, None).is_ok());
        for through in [day(2027, 3, 31), day(2027, 2, 28), day(2026, 12, 31)] {
            assert!(is_invalid(check(through, closed, None)), "{through}");
        }
    }

    #[test]
    fn through_must_not_be_before_the_opening() {
        let opening = Some(day(2027, 1, 1));
        assert!(check(day(2027, 1, 31), None, opening).is_ok());
        assert!(check(day(2027, 3, 31), None, opening).is_ok());
        assert!(is_invalid(check(day(2026, 12, 31), None, opening)));
        let later = Some(day(2027, 3, 15));
        assert!(is_invalid(check(day(2027, 2, 28), None, later)));
        assert!(check(day(2027, 3, 31), None, later).is_ok());
    }
}
