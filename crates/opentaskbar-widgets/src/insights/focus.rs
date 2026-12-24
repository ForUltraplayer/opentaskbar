//! Daily focus session log and streak.

use std::collections::BTreeMap;

use opentaskbar_core::{civil_from_days, days_from_civil};
use serde_json::{Value, json};

/// Maximum number of local calendar days retained in a [`FocusSessionLog`].
pub const MAX_DAYS: usize = 400;

const FORMAT_VERSION: u64 = 1;
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_JSON_ITEMS: usize = MAX_DAYS * 4;
const MAX_SESSIONS_PER_DAY: u64 = 1_500;
const MAX_MINUTES_PER_DAY: u64 = 1_500;

/// A validated local calendar date `(year, month, day)`.
///
/// Day stepping uses civil day-number arithmetic rather than wall-clock seconds,
/// so daylight-saving transitions never skip or duplicate a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl LocalDate {
    /// Validates `(year, month, day)` as a real Gregorian calendar date in `1970..=9999`.
    #[must_use]
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day)
        {
            return None;
        }
        let days = days_from_civil(i64::from(year), i64::from(month), i64::from(day));
        let (ry, rm, rd) = civil_from_days(days);
        (ry == i64::from(year) && rm == i64::from(month) && rd == i64::from(day)).then_some(Self {
            year,
            month,
            day,
        })
    }

    /// Days since `1970-01-01` (civil calendar, independent of time zone and DST).
    #[must_use]
    pub fn days_since_epoch(self) -> i64 {
        days_from_civil(
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        )
    }

    /// Inverse of [`Self::days_since_epoch`], bounded to `1970..=9999`.
    #[must_use]
    pub fn from_days_since_epoch(days: i64) -> Option<Self> {
        let (y, m, d) = civil_from_days(days);
        let year = i32::try_from(y).ok()?;
        let month = u8::try_from(m).ok()?;
        let day = u8::try_from(d).ok()?;
        Self::new(year, month, day)
    }

    /// Shifts this date by `delta` calendar days without touching any clock or DST rules.
    #[must_use]
    pub fn add_days(self, delta: i64) -> Option<Self> {
        self.days_since_epoch()
            .checked_add(delta)
            .and_then(Self::from_days_since_epoch)
    }

    /// Formats as `YYYY-MM-DD`.
    #[must_use]
    pub fn format_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Strictly parses `YYYY-MM-DD` and validates that the calendar date exists.
    #[must_use]
    pub fn parse_iso(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let year: i32 = text.get(0..4)?.parse().ok()?;
        let month: u8 = text.get(5..7)?.parse().ok()?;
        let day: u8 = text.get(8..10)?.parse().ok()?;
        Self::new(year, month, day)
    }
}

/// Finished focus totals recorded on one local calendar day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusDay {
    pub sessions: u64,
    pub minutes: u64,
}

/// Bounded per-day log of finished focus sessions (at most [`MAX_DAYS`] days).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusSessionLog {
    days: BTreeMap<LocalDate, FocusDay>,
}

impl FocusSessionLog {
    #[must_use]
    pub fn len(&self) -> usize {
        self.days.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }

    /// Adds finished `sessions` and `minutes` to `date`, keeping at most [`MAX_DAYS`] newest days.
    pub fn record(&mut self, date: LocalDate, sessions: u64, minutes: u64) {
        if sessions == 0 && minutes == 0 {
            return;
        }
        let entry = self.days.entry(date).or_default();
        entry.sessions = entry
            .sessions
            .saturating_add(sessions)
            .min(MAX_SESSIONS_PER_DAY);
        entry.minutes = entry
            .minutes
            .saturating_add(minutes)
            .min(MAX_MINUTES_PER_DAY);
        self.trim();
    }

    /// Totals recorded on `today` (zeros when no sessions were recorded on that day).
    #[must_use]
    pub fn today(&self, today: LocalDate) -> FocusDay {
        self.days.get(&today).copied().unwrap_or_default()
    }

    /// Consecutive calendar days with at least one finished session ending on `today`,
    /// or ending on yesterday when `today` has none yet.
    #[must_use]
    pub fn streak(&self, today: LocalDate) -> u32 {
        let has_session =
            |date: LocalDate| self.days.get(&date).is_some_and(|entry| entry.sessions > 0);
        let mut cursor = if has_session(today) {
            today
        } else if let Some(yesterday) = today.add_days(-1)
            && has_session(yesterday)
        {
            yesterday
        } else {
            return 0;
        };
        let mut count = 0u32;
        while has_session(cursor) {
            count = count.saturating_add(1);
            let Some(prev) = cursor.add_days(-1) else {
                break;
            };
            cursor = prev;
        }
        count
    }

    /// Seven calendar days ending on `today` (oldest first), with zero entries for empty days.
    #[must_use]
    pub fn last_seven_days(&self, today: LocalDate) -> Vec<(LocalDate, FocusDay)> {
        (-6..=0)
            .filter_map(|offset| {
                let date = today.add_days(offset)?;
                Some((date, self.today(date)))
            })
            .collect()
    }

    /// Serializes the log to versioned JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let days: Vec<Value> = self
            .days
            .iter()
            .map(|(date, entry)| {
                json!({
                    "date": date.format_iso(),
                    "sessions": entry.sessions,
                    "minutes": entry.minutes,
                })
            })
            .collect();
        json!({
            "version": FORMAT_VERSION,
            "days": days,
        })
        .to_string()
    }

    /// Parses a versioned JSON log; rejects corrupt, oversized or absurd inputs without panicking.
    #[must_use]
    pub fn from_json(text: &str) -> Option<Self> {
        if text.len() > MAX_JSON_BYTES {
            return None;
        }
        let value: Value = serde_json::from_str(text).ok()?;
        let obj = value.as_object()?;
        if obj.get("version")?.as_u64()? != FORMAT_VERSION {
            return None;
        }
        let items = obj.get("days")?.as_array()?;
        if items.len() > MAX_JSON_ITEMS {
            return None;
        }
        let mut log = Self::default();
        for item in items {
            let entry = item.as_object()?;
            let date_str = entry.get("date")?.as_str()?;
            let date = LocalDate::parse_iso(date_str)?;
            let sessions = entry.get("sessions")?.as_u64()?;
            let minutes = entry.get("minutes")?.as_u64()?;
            if sessions > MAX_SESSIONS_PER_DAY || minutes > MAX_MINUTES_PER_DAY {
                return None;
            }
            if sessions > 0 || minutes > 0 {
                log.record(date, sessions, minutes);
            }
        }
        Some(log)
    }

    fn trim(&mut self) {
        while self.days.len() > MAX_DAYS {
            let _ = self.days.pop_first();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> LocalDate {
        LocalDate::new(year, month, day).expect("valid date")
    }

    #[test]
    fn json_round_trip_preserves_days() {
        let mut log = FocusSessionLog::default();
        let d1 = date(2026, 12, 23);
        let d2 = date(2026, 12, 24);
        log.record(d1, 2, 50);
        log.record(d2, 1, 25);
        log.record(d2, 2, 50);

        let raw = log.to_json();
        let restored = FocusSessionLog::from_json(&raw).expect("valid round trip");
        assert_eq!(restored, log);
        assert_eq!(
            restored.today(d1),
            FocusDay {
                sessions: 2,
                minutes: 50
            }
        );
        assert_eq!(
            restored.today(d2),
            FocusDay {
                sessions: 3,
                minutes: 75
            }
        );
    }

    #[test]
    fn corrupt_or_absurd_json_is_rejected() {
        let bad_inputs = [
            "",
            "not json",
            "{}",
            r#"{"version":2,"days":[]}"#,
            r#"{"version":1,"days":"nope"}"#,
            r#"{"version":1,"days":[{"date":"2026-02-29","sessions":1,"minutes":25}]}"#,
            r#"{"version":1,"days":[{"date":"2026-13-01","sessions":1,"minutes":25}]}"#,
            r#"{"version":1,"days":[{"date":"2026-01-01","sessions":-1,"minutes":25}]}"#,
            r#"{"version":1,"days":[{"date":"2026-01-01","sessions":999999,"minutes":25}]}"#,
            r#"{"version":1,"days":[{"date":"2026-01-01","sessions":1,"minutes":999999}]}"#,
            r#"{"version":1,"days":[{"date":"2026-01-01"}]}"#,
        ];
        for bad in bad_inputs {
            assert_eq!(FocusSessionLog::from_json(bad), None, "{bad}");
        }
        let huge = " ".repeat(MAX_JSON_BYTES + 1);
        assert_eq!(FocusSessionLog::from_json(&huge), None);
    }

    #[test]
    fn log_stays_bounded_to_max_days() {
        let mut log = FocusSessionLog::default();
        let start = date(2025, 1, 1);
        for i in 0..450i64 {
            let d = start.add_days(i).expect("date in range");
            log.record(d, 1, 25);
        }
        assert_eq!(log.len(), MAX_DAYS);
        // Oldest 50 days were evicted; newest 400 remain.
        assert_eq!(log.today(start), FocusDay::default());
        assert_eq!(log.today(start.add_days(49).unwrap()), FocusDay::default());
        assert_eq!(
            log.today(start.add_days(50).unwrap()),
            FocusDay {
                sessions: 1,
                minutes: 25
            }
        );
        assert_eq!(
            log.today(start.add_days(449).unwrap()),
            FocusDay {
                sessions: 1,
                minutes: 25
            }
        );
    }

    #[test]
    fn streak_crosses_month_leap_day_and_year_ends() {
        let mut log = FocusSessionLog::default();
        // Cross Feb 28 -> Feb 29 (leap year 2024) -> Mar 1
        for d in [date(2024, 2, 28), date(2024, 2, 29), date(2024, 3, 1)] {
            log.record(d, 1, 25);
        }
        assert_eq!(log.streak(date(2024, 3, 1)), 3);

        // Cross Dec 31 -> Jan 1
        let mut year_log = FocusSessionLog::default();
        for d in [date(2026, 12, 30), date(2026, 12, 31), date(2027, 1, 1)] {
            year_log.record(d, 1, 25);
        }
        assert_eq!(year_log.streak(date(2027, 1, 1)), 3);
    }

    #[test]
    fn streak_stops_at_a_gap() {
        let mut log = FocusSessionLog::default();
        log.record(date(2026, 5, 1), 1, 25);
        log.record(date(2026, 5, 2), 1, 25);
        // Gap on May 3
        log.record(date(2026, 5, 4), 1, 25);
        log.record(date(2026, 5, 5), 2, 50);

        assert_eq!(log.streak(date(2026, 5, 5)), 2);
    }

    #[test]
    fn streak_continues_from_yesterday_when_today_has_none_yet() {
        let mut log = FocusSessionLog::default();
        log.record(date(2026, 6, 10), 1, 25);
        log.record(date(2026, 6, 11), 1, 25);

        // Today (June 12) has no session yet -> streak is still 2.
        assert_eq!(log.streak(date(2026, 6, 12)), 2);
        // By June 13 with no session on June 12 or 13 -> streak is 0.
        assert_eq!(log.streak(date(2026, 6, 13)), 0);
    }

    #[test]
    fn dates_and_streaks_are_dst_independent() {
        // US spring-forward (2026-03-08) and fall-back (2026-11-01),
        // EU spring-forward (2026-03-29) and fall-back (2026-10-25).
        for anchor in [
            date(2026, 3, 7),
            date(2026, 3, 28),
            date(2026, 10, 24),
            date(2026, 10, 31),
        ] {
            let mut log = FocusSessionLog::default();
            for offset in 0..4i64 {
                let d = anchor.add_days(offset).expect("valid shifted date");
                assert_eq!(d.days_since_epoch() - anchor.days_since_epoch(), offset);
                log.record(d, 1, 25);
            }
            let end = anchor.add_days(3).unwrap();
            assert_eq!(log.streak(end), 4);
            assert_eq!(log.last_seven_days(end).len(), 7);
        }
    }
}
