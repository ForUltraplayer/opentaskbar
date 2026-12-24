//! Focus streak and daily sessions of the focus flyout.

use std::borrow::Cow;
use std::sync::Mutex;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{BarChartPoint, FlyoutBlock};
use opentaskbar_widgets::insights::focus::{FocusSessionLog, LocalDate};

use crate::WidgetRuntime;
use crate::insights::PollContext;
use crate::local_store::{self, JsonDocument, JsonFile};

const FILE_NAME: &str = "focus-sessions.json";

#[derive(Default)]
struct StoredFocusLog(FocusSessionLog);

impl JsonDocument for StoredFocusLog {
    fn to_json(&self) -> String {
        self.0.to_json()
    }

    fn from_json(text: &str) -> Option<Self> {
        FocusSessionLog::from_json(text).map(Self)
    }
}

#[derive(Default)]
pub struct State {
    file: Mutex<Option<JsonFile<StoredFocusLog>>>,
}

fn any_focus_insight_enabled(settings: &DockSettings) -> bool {
    settings.insight_enabled(WidgetInsight::FocusStreak)
        || settings.insight_enabled(WidgetInsight::FocusDailySessions)
}

fn local_today() -> LocalDate {
    let info = crate::telemetry::local_clock_info();
    LocalDate::new(
        info.year,
        info.month.clamp(1, 12) as u8,
        info.day.clamp(1, 31) as u8,
    )
    .unwrap_or(LocalDate {
        year: 1970,
        month: 1,
        day: 1,
    })
}

pub(super) fn poll(rt: &mut WidgetRuntime, settings: &DockSettings, _context: PollContext) {
    if !rt.insights.live
        || !any_focus_insight_enabled(settings)
        || !settings.is_widget_enabled("focus")
    {
        return;
    }
    let mut guard = rt
        .insights
        .focus
        .file
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let file = guard.get_or_insert_with(|| JsonFile::new(local_store::data_path(FILE_NAME)));
    if file.loaded().is_none() {
        let _ = file.get();
    }
    drop(guard);
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    is_dark: bool,
) -> Vec<FlyoutBlock> {
    let show_streak = settings.insight_enabled(WidgetInsight::FocusStreak);
    let show_daily = settings.insight_enabled(WidgetInsight::FocusDailySessions);
    if !show_streak && !show_daily {
        return Vec::new();
    }
    let log = {
        let guard = rt
            .insights
            .focus
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .as_ref()
            .and_then(|file| file.loaded().map(|doc| doc.0.clone()))
            .unwrap_or_default()
    };
    build_blocks(&log, local_today(), show_streak, show_daily, is_dark)
}

fn build_blocks(
    log: &FocusSessionLog,
    today: LocalDate,
    show_streak: bool,
    show_daily: bool,
    is_dark: bool,
) -> Vec<FlyoutBlock> {
    let mut out = Vec::new();

    if show_streak {
        let days = log.streak(today);
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::FocusStreak)),
            value: loc::t(loc::Key::FocusStreakDays.arg(&days.to_string())),
        });
    }

    if show_daily {
        let entry = log.today(today);
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::FocusSessionsToday)),
            value: entry.sessions.to_string(),
        });
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::FocusMinutesToday)),
            value: loc::t(loc::Key::FocusMinutesValue.arg(&entry.minutes.to_string())),
        });
        let seven_days = log.last_seven_days(today);
        if seven_days.iter().any(|(_, day)| day.sessions > 0) {
            let bars = seven_days
                .into_iter()
                .map(|(date, day)| {
                    let weekday =
                        crate::telemetry::weekday_short_name(crate::telemetry::weekday_of(
                            date.year,
                            u32::from(date.month),
                            u32::from(date.day),
                        ));
                    BarChartPoint {
                        label: weekday,
                        value: day.sessions as f32,
                        display_value: day.sessions.to_string(),
                    }
                })
                .collect();
            out.push(FlyoutBlock::BarChart {
                label: String::new(),
                bars,
                accent: opentaskbar_design::active_palette(is_dark).accent,
                unit_suffix: String::new(),
            });
        }
    }

    out
}

/// Called once for focus phases that ran to their end; skipped phases never get
/// here. `minutes` is the focus time of all `sessions` together.
pub(crate) fn record_finished_sessions(
    rt: &mut WidgetRuntime,
    settings: &DockSettings,
    sessions: u64,
    minutes: u64,
) {
    if !rt.insights.live || sessions == 0 || !any_focus_insight_enabled(settings) {
        return;
    }
    let today = local_today();
    let mut guard = rt
        .insights
        .focus
        .file
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let file = guard.get_or_insert_with(|| JsonFile::new(local_store::data_path(FILE_NAME)));
    file.get().0.record(today, sessions, minutes);
    file.save_background();
    drop(guard);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> LocalDate {
        LocalDate::new(year, month, day).expect("valid date")
    }

    #[test]
    fn disabled_insights_return_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }

    #[test]
    fn streak_and_daily_sessions_render_expected_rows_and_chart() {
        let mut log = FocusSessionLog::default();
        let today = date(2026, 12, 24);
        log.record(date(2026, 12, 23), 1, 25);
        log.record(today, 3, 75);

        let blocks = build_blocks(&log, today, true, true, true);
        assert_eq!(blocks.len(), 4);

        let FlyoutBlock::StatRow {
            ref label,
            ref value,
        } = blocks[0]
        else {
            panic!("expected streak StatRow");
        };
        assert_eq!(label.as_ref(), loc::t(loc::Key::FocusStreak));
        assert_eq!(value, &loc::t(loc::Key::FocusStreakDays.arg("2")));

        let FlyoutBlock::StatRow {
            ref label,
            ref value,
        } = blocks[1]
        else {
            panic!("expected sessions StatRow");
        };
        assert_eq!(label.as_ref(), loc::t(loc::Key::FocusSessionsToday));
        assert_eq!(value, "3");

        let FlyoutBlock::StatRow {
            ref label,
            ref value,
        } = blocks[2]
        else {
            panic!("expected minutes StatRow");
        };
        assert_eq!(label.as_ref(), loc::t(loc::Key::FocusMinutesToday));
        assert_eq!(value, &loc::t(loc::Key::FocusMinutesValue.arg("75")));

        let FlyoutBlock::BarChart { ref bars, .. } = blocks[3] else {
            panic!("expected 7-day BarChart");
        };
        assert_eq!(bars.len(), 7);
        assert_eq!(bars[5].display_value, "1");
        assert_eq!(bars[6].display_value, "3");
    }

    #[test]
    fn empty_log_keeps_real_zeros_and_omits_empty_chart() {
        let log = FocusSessionLog::default();
        let today = date(2026, 12, 24);
        let blocks = build_blocks(&log, today, true, true, false);
        assert_eq!(blocks.len(), 3);
        let FlyoutBlock::StatRow { ref value, .. } = blocks[1] else {
            panic!("expected sessions StatRow");
        };
        assert_eq!(value, "0");
    }
}
