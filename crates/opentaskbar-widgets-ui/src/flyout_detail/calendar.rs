//! Clock flyout calendar: holiday annotations for the displayed month and
//! navigation state for the open flyout. Changing the visible weeks must not
//! change which day owns the note editor.
mod years;

use crate::{reminders::LocalDate, telemetry};
use opentaskbar_core::i18n::{self as loc, Key};
use opentaskbar_core::settings::CalendarSettings;
use opentaskbar_core::settings::HolidayRegion as Region;
use opentaskbar_ui::flyout::{CalendarLabel, CalendarView, CalendarWeeks};
use opentaskbar_widgets::telemetry::days_in_month;
use opentaskbar_widgets::telemetry::holidays::{self, Schedule};
use std::sync::Arc;

type Date = (i32, u32, u32);

// State Council notices 2025/7 and 2026/10. Hong Kong general holidays
// (gazette announcements 2025-05-16 and 2026-05-15), excluding regular Sundays.
// Only mark published dates; festival dates alone never imply time off.
fn schedule(region: Region, (year, month, day): Date) -> Option<Schedule> {
    match (region, year, month * 100 + day) {
        (Region::MainlandChina, 2026, 104 | 214 | 228 | 509 | 920 | 1010)
        | (Region::MainlandChina, 2027, 131 | 214 | 508 | 926 | 1009) => Some(Schedule::Work),
        (
            Region::MainlandChina,
            2026,
            101..=103 | 215..=223 | 404..=406 | 501..=505 | 619..=621 | 925..=927 | 1001..=1007,
        )
        | (
            Region::MainlandChina,
            2027,
            101..=103 | 205..=213 | 403..=405 | 501..=505 | 609 | 915 | 1001..=1007,
        )
        | (
            Region::HongKong,
            2026,
            101
            | 217..=219
            | 403
            | 404
            | 406
            | 407
            | 501
            | 525
            | 619
            | 701
            | 926
            | 1001
            | 1019
            | 1225
            | 1226,
        )
        | (
            Region::HongKong,
            2027,
            101 | 206 | 208 | 209 | 326 | 327 | 329 | 405 | 501 | 513 | 609 | 701 | 916 | 1001
            | 1008 | 1225 | 1227,
        ) => Some(Schedule::Off),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lunar {
    month: usize,
    day: usize,
    leap: bool,
    eve: bool,
}

fn almanac((year, month, day): Date) -> Option<(Lunar, Option<usize>)> {
    if !(1970..=2100).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
    {
        return None;
    }
    let index = (year - 1969) as usize;
    let (new_year, _, _, terms) = years::YEARS[index];
    let term = ((month as usize - 1) * 2..month as usize * 2).find(|&i| u32::from(terms[i]) == day);
    let mut ordinal = (1..month).map(|m| days_in_month(year, m)).sum::<u32>() + day;
    let previous = ordinal < new_year;
    if previous {
        ordinal += (1..=12).map(|m| days_in_month(year - 1, m)).sum::<u32>();
    }
    let (start, leap, lengths, _) = years::YEARS[index - usize::from(previous)];
    let mut offset = ordinal - start;
    let count = 12 + usize::from(leap != 0);
    for i in 0..count {
        let length = 29 + u32::from((lengths >> i) & 1);
        if offset < length {
            let lunar = Lunar {
                month: i + 1 - usize::from(leap != 0 && i >= leap),
                day: offset as usize + 1,
                leap: leap != 0 && i == leap,
                eve: i + 1 == count && offset + 1 == length,
            };
            return Some((lunar, term));
        }
        offset -= length;
    }
    None
}

fn festival(region: Region, (y, m, d): Date) -> Option<Key> {
    Some(match (m, d) {
        (1, 1) => Key::CalendarNewYear,
        (12, 24) => Key::CalendarChristmasEve,
        (12, 25) => Key::CalendarChristmas,
        _ if !matches!(region, Region::MainlandChina | Region::HongKong) => return None,
        (5, 1) => Key::CalendarLabour,
        (10, 1) => Key::CalendarNational,
        (7, 1) if region == Region::HongKong => Key::CalendarEstablishment,
        _ if region == Region::HongKong && matches!((y, m, d), (2026, 4, 3) | (2027, 3, 26)) => {
            Key::CalendarGoodFriday
        }
        _ if region == Region::HongKong && matches!((y, m, d), (2026, 4, 6) | (2027, 3, 29)) => {
            Key::CalendarEasterMonday
        }
        _ => return None,
    })
}

fn traditional(region: Region, l: Lunar) -> Option<Key> {
    Some(match (l.month, l.day) {
        _ if l.eve => Key::CalendarEve,
        _ if l.leap => return None,
        (1, 1) => Key::CalendarSpring,
        (1, 15) => Key::CalendarLantern,
        (4, 8) if region == Region::HongKong => Key::CalendarBuddha,
        (5, 5) => Key::CalendarDragonBoat,
        (7, 7) => Key::CalendarQixi,
        (8, 15) => Key::CalendarMidAutumn,
        (9, 9) => Key::CalendarChongyang,
        (12, 8) => Key::CalendarLaba,
        _ => return None,
    })
}

fn name(key: Key, index: usize) -> &'static str {
    loc::t(key).split('|').nth(index).unwrap_or_default()
}

pub(super) struct Calendar {
    data: Option<Arc<holidays::Data>>,
    region: Region,
    settings: CalendarSettings,
}

#[derive(Default)]
pub(super) struct Annotation {
    published: Option<String>,
    festival: Option<Key>,
    traditional: Option<Key>,
    term: Option<&'static str>,
    lunar: Option<Lunar>,
    status: Option<Schedule>,
}

impl Calendar {
    pub(super) fn new(settings: CalendarSettings) -> Self {
        let region = holidays::resolve(settings.region);
        Self {
            region,
            settings,
            data: holidays::snapshot(region),
        }
    }

    pub(super) fn day(&self, date: Date) -> Annotation {
        let s = self.settings;
        let data = (matches!(self.region, Region::MainlandChina | Region::HongKong)
            && (s.festivals || s.lunar || s.terms))
            .then(|| almanac(date))
            .flatten();
        let lunar = data.map(|(l, _)| l);
        let term = data.and_then(|(_, t)| t);
        let published = self.data.as_ref().and_then(|data| data.day(date));
        let festival = s.festivals.then(|| festival(self.region, date)).flatten();
        let traditional = lunar
            .filter(|_| s.festivals)
            .and_then(|l| traditional(self.region, l));
        Annotation {
            published: published
                .filter(|v| {
                    s.festivals && festival.is_none() && traditional.is_none() && !v.name.is_empty()
                })
                .map(|v| v.name.clone()),
            festival,
            traditional,
            term: term
                .filter(|&i| s.terms || (s.festivals && i == 6))
                .map(|i| name(Key::CalendarSolarNames, i)),
            lunar: lunar.filter(|_| s.lunar),
            status: if !s.schedule {
                None
            } else if self.data.as_ref().is_some_and(|v| v.covers(date.0)) {
                published.map(|v| v.status)
            } else {
                schedule(self.region, date)
            },
        }
    }
}

impl Annotation {
    pub(super) fn heading(&self) -> Option<&str> {
        self.title().or(self.published.as_deref())
    }

    fn title(&self) -> Option<&'static str> {
        self.festival.or(self.traditional).map(loc::t).or(self.term)
    }

    pub(super) fn label(&self) -> CalendarLabel {
        let title = self.title();
        let text = title
            .or_else(|| {
                self.lunar.map(|l| {
                    if l.day == 1 {
                        name(Key::CalendarLunarMonths, l.month - 1)
                    } else {
                        name(Key::CalendarLunarDays, l.day - 1)
                    }
                })
            })
            .unwrap_or_default();
        CalendarLabel {
            text,
            highlighted: title.is_some(),
            badge: match self.status {
                Some(Schedule::Off) => loc::t(Key::CalendarRestMark),
                Some(Schedule::Work) => loc::t(Key::CalendarWorkMark),
                None => "",
            },
        }
    }

    pub(super) fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some(l) = self.lunar {
            let format = if l.leap {
                Key::CalendarLeapDate
            } else {
                Key::CalendarLunarDate
            };
            parts.push(loc::t(format.args(&[
                name(Key::CalendarLunarMonths, l.month - 1),
                name(Key::CalendarLunarDays, l.day - 1),
            ])));
        }
        for text in [
            self.published.as_deref(),
            self.festival.map(loc::t),
            self.traditional.map(loc::t),
            self.term,
            self.status.map(|status| {
                loc::t(match status {
                    Schedule::Off => Key::CalendarDayOff,
                    Schedule::Work => Key::CalendarWorkday,
                })
            }),
        ]
        .into_iter()
        .flatten()
        {
            parts.push(text.to_owned());
        }
        parts.join(" · ")
    }
}

pub(super) const FIRST_CELL: u32 = 100;
pub(super) const LAST_CELL: u32 = FIRST_CELL + CalendarWeeks::CELLS - 1;

#[derive(Clone, Copy)]
pub(super) struct CalendarPage {
    pub weeks: CalendarWeeks,
    pub selected: Option<LocalDate>,
    pub view: CalendarView,
}

impl CalendarPage {
    pub(super) fn new(
        (year, month): (i32, u32),
        selected: Option<LocalDate>,
        view: CalendarView,
    ) -> Self {
        Self {
            weeks: CalendarWeeks::for_month(year, month, telemetry::first_day_of_week()),
            selected,
            view,
        }
    }

    pub(super) fn today(date: LocalDate) -> Self {
        Self::new((date.0, date.1), Some(date), CalendarView::Days)
    }

    /// Return true when a new selection should reset the notes panel.
    pub(super) fn click(&mut self, id: u32, today: LocalDate) -> bool {
        let (mut year, mut month) = self.weeks.month();
        match id {
            6 => {
                *self = Self::today(today);
                return true;
            }
            1 | 5 => {
                let step = match self.view {
                    CalendarView::Days => 1,
                    CalendarView::Months => 10,
                    CalendarView::Years => 100,
                };
                year += if id == 1 { -step } else { step };
            }
            2 | 4 => {
                let direction = if id == 2 { -1 } else { 1 };
                match self.view {
                    CalendarView::Days => {
                        let index = year * 12 + month as i32 - 1 + direction;
                        if !(1970 * 12..2101 * 12).contains(&index) {
                            return false;
                        }
                        year = index / 12;
                        month = (index % 12 + 1) as u32;
                    }
                    CalendarView::Months => year += direction,
                    CalendarView::Years => year += 10 * direction,
                }
            }
            3 => {
                self.view = match self.view {
                    CalendarView::Days => CalendarView::Months,
                    CalendarView::Months => CalendarView::Years,
                    CalendarView::Years => {
                        *self = Self::today(today);
                        return true;
                    }
                };
                return false;
            }
            FIRST_CELL..=LAST_CELL => {
                let cell = id - FIRST_CELL;
                match self.view {
                    CalendarView::Days => {
                        let Some(picked) = self.weeks.date(cell) else {
                            return false;
                        };
                        self.selected = Some(picked);
                        return true;
                    }
                    CalendarView::Months if cell < 12 => {
                        month = cell + 1;
                        self.view = CalendarView::Days;
                    }
                    CalendarView::Years if cell < 12 => {
                        year = year / 10 * 10 - 1 + cell as i32;
                        self.view = CalendarView::Months;
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        self.weeks = CalendarWeeks::for_month(year, month, self.weeks.first_weekday());
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        WidgetRuntime,
        reminders::{LocalMoment, ReminderBook},
    };
    use opentaskbar_core::settings::DockSettings;
    use opentaskbar_ui::flyout::FlyoutBlock;

    #[test]
    fn calendar_dates_cover_navigation_and_leap_months() {
        for year in 1970..=2100 {
            let mut terms = Vec::new();
            let mut new_years = 0;
            for month in 1..=12 {
                for day in 1..=days_in_month(year, month) {
                    let (l, term) = almanac((year, month, day)).unwrap();
                    assert!((1..=12).contains(&l.month) && (1..=30).contains(&l.day));
                    new_years += usize::from(l.month == 1 && l.day == 1 && !l.leap);
                    terms.extend(term);
                }
            }
            assert_eq!(new_years, 1);
            assert!(terms.into_iter().eq(0..24));
        }
        assert!(almanac((2100, 2, 29)).is_none());
        assert!(almanac((1969, 12, 31)).is_none());
        let (l, _) = almanac((2025, 7, 25)).unwrap();
        assert_eq!((l.month, l.day, l.leap), (6, 1, true));
        let (l, _) = almanac((2026, 12, 25)).unwrap();
        assert_eq!((l.month, l.day, l.leap), (11, 17, false));
        assert_eq!(almanac((2026, 12, 22)).unwrap().1, Some(23));
    }

    #[test]
    fn festivals_and_schedules_are_independent() {
        let mut cal = Calendar::new(CalendarSettings {
            region: Region::MainlandChina,
            ..Default::default()
        });
        let christmas = cal.day((2026, 12, 25));
        assert_eq!(christmas.festival, Some(Key::CalendarChristmas));
        assert_eq!(christmas.status, None);
        assert_eq!(cal.day((2027, 2, 5)).traditional, Some(Key::CalendarEve));
        assert_eq!(cal.day((2027, 2, 6)).traditional, Some(Key::CalendarSpring));
        assert_eq!(cal.day((2027, 2, 14)).status, Some(Schedule::Work));
        assert_eq!(
            cal.day((2026, 9, 25)).traditional,
            Some(Key::CalendarMidAutumn)
        );
        let both = cal.day((2020, 10, 1));
        assert_eq!(both.traditional, Some(Key::CalendarMidAutumn));
        assert_eq!(both.festival, Some(Key::CalendarNational));
        assert_eq!(both.status, None);
        cal.region = Region::HongKong;
        assert_eq!(cal.day((2026, 12, 25)).status, Some(Schedule::Off));
        assert_eq!(cal.day((2027, 2, 14)).status, None);
        assert_eq!(cal.day((2027, 2, 9)).status, Some(Schedule::Off));
        cal.settings.lunar = false;
        cal.settings.terms = false;
        assert_eq!(cal.day((2027, 2, 6)).traditional, Some(Key::CalendarSpring));
        cal.settings.festivals = false;
        assert_ne!(cal.day((2027, 2, 6)).label().badge, "");
        cal.settings.schedule = false;
        assert_eq!(cal.day((2027, 2, 6)).detail(), "");
        assert_eq!(cal.day((2026, 12, 22)).detail(), "");
    }

    #[test]
    fn calendar_settings_load_old_profiles_and_preserve_overrides() {
        let defaults: CalendarSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults, CalendarSettings::default());
        let settings: CalendarSettings =
            serde_json::from_str(r#"{"Region":"HongKong","Schedule":false}"#).unwrap();
        assert_eq!(settings.region, Region::HongKong);
        assert!(!settings.schedule && settings.lunar);
        let saved = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<CalendarSettings>(&saved).unwrap(),
            settings
        );
    }

    #[test]
    fn calendar_scroll_keeps_selection_and_rebases_dots_across_new_year() {
        let today = (2026, 12, 25);
        let mut page = CalendarPage::today(today);
        page.weeks = CalendarWeeks::for_month(2026, 12, 1);
        let mut book = ReminderBook::default();
        book.add_note((2027, 1, 1), "day note").unwrap();
        book.add(
            LocalMoment {
                date: (2027, 1, 11),
                minute: 660,
            },
            "appointment",
            LocalMoment {
                date: today,
                minute: 600,
            },
        )
        .unwrap();
        for (step, note, reminder) in [(0, 32, 42), (1, 25, 35), (2, 18, 28)] {
            page.weeks = CalendarWeeks::for_month(2026, 12, 1).shifted(step);
            let spec = WidgetRuntime::calendar_at(
                page,
                &book,
                None,
                &DockSettings::default(),
                today,
                10,
                0,
                "10:00".into(),
            );
            let FlyoutBlock::CalendarGrid {
                weeks,
                selected,
                note_cells,
                marked_cells,
                ..
            } = &spec.blocks[1]
            else {
                panic!("missing day grid")
            };
            assert_eq!(*selected, Some(today));
            assert_eq!(*note_cells, 1 << note);
            assert_eq!(*marked_cells, 1 << reminder);
            assert_eq!(weeks.date(note), Some((2027, 1, 1)));
            assert_eq!(weeks.date(reminder), Some((2027, 1, 11)));
        }
        let scrolled = page.weeks;
        assert!(page.click(117, today));
        assert_eq!(page.selected, Some((2026, 12, 31)));
        assert_eq!(page.weeks, scrolled);
        assert!(page.click(118, today));
        assert_eq!(page.selected, Some((2027, 1, 1)));
        assert_eq!(page.weeks, scrolled);
        assert!(page.click(142, today)); // Partially visible next row.
        assert_eq!(page.selected, scrolled.date(42));
        assert!(page.click(6, today));
        assert_eq!(page.selected, Some(today));
        assert_eq!(page.weeks, CalendarPage::today(today).weeks);
    }

    #[test]
    fn calendar_arrows_and_picker_follow_visible_month_and_stop_at_limits() {
        let today = (2026, 12, 25);
        let mut page = CalendarPage::today(today);
        page.weeks = CalendarWeeks::for_month(2026, 12, 1).shifted(2);
        assert!(!page.click(4, today));
        assert_eq!(page.weeks.month(), (2027, 2));
        page.click(2, today);
        assert_eq!(page.weeks.month(), (2027, 1));
        page.click(3, today);
        page.click(3, today);
        assert_eq!(page.view, CalendarView::Years);
        page.click(105, today); // 2019 + 5
        assert_eq!(page.view, CalendarView::Months);
        page.click(101, today);
        assert_eq!(page.view, CalendarView::Days);
        assert_eq!(page.weeks.month(), (2024, 2));
        assert_eq!(page.selected, Some(today));
        for (year, month, id) in [(1970, 1, 2), (2100, 12, 4)] {
            page.weeks = CalendarWeeks::for_month(year, month, 1);
            page.click(id, today);
            assert_eq!(page.weeks.month(), (year, month));
        }
    }
}
