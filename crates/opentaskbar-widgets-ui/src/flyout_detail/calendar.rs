//! Navigation belongs to the open clock flyout. Changing the visible weeks
//! must not change which day owns the note editor.
use crate::{reminders::LocalDate, telemetry};
use opentaskbar_ui::flyout::{CalendarView, CalendarWeeks};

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
    use opentaskbar_ui::flyout::FlyoutBlock;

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
            let spec = WidgetRuntime::calendar_at(page, &book, None, today, 10, 0, "10:00".into());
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
