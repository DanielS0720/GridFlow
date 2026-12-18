//! Where "today" comes from for business dates: the period close and the reports.

use chrono::{NaiveDate, Utc};

/// The source of today's date. Handlers read it from [`AppState::clock`](crate::AppState) and
/// never call `Utc::now()` or `Local::now()` for a business date, so tests can fix the day.
pub trait Clock: Send + Sync {
    /// Today's date.
    fn today(&self) -> NaiveDate;
}

/// Today in the server's UTC date, the date Phase 2's period close has always used.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn today(&self) -> NaiveDate {
        Utc::now().date_naive()
    }
}

/// A clock stopped on one day, for tests.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub NaiveDate);

impl Clock for FixedClock {
    fn today(&self) -> NaiveDate {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_clock_always_answers_its_day() {
        let day = NaiveDate::from_ymd_opt(2027, 4, 15).unwrap();
        assert_eq!(FixedClock(day).today(), day);
        assert_eq!(FixedClock(day).today(), day);
    }

    #[test]
    fn the_system_clock_is_the_utc_date() {
        let before = Utc::now().date_naive();
        let today = SystemClock.today();
        let after = Utc::now().date_naive();
        assert!(before <= today && today <= after);
    }
}
