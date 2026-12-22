//! Screen Time widget adapter: builds dock chip specs, live flyout specs,
//! localized date/duration formatting, async icon prefetching, and deterministic
//! sample fixtures for Settings previews and visual verification.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use opentaskbar_core::i18n as loc;
use opentaskbar_platform::screen_time::{cached_app_icon, extract_app_icon_cached};
use opentaskbar_ui::chip_spec::{ScreenTimeChipApp, WidgetChipSpec};
use opentaskbar_ui::flyout::{
    FlyoutBlock, FlyoutIcon, FlyoutSpec, LiveUpdateHandle, ScreenTimeAppRow, ScreenTimeDayBar,
    ScreenTimePanelSpec, format_screen_time_duration,
};
use opentaskbar_widgets::screen_time::{CivilDate, ScreenTimeStore, ScreenTimeTracker};

use crate::NotifyDataReadyCallback;

/// Tracker slot shared by every dock window's runtime in this process, so a
/// secondary dock's flyout reads the same live data the primary dock records
/// and only one writer ever owns `screen-time.json`.
pub type SharedScreenTime = Arc<Mutex<Option<ScreenTimeTracker>>>;

/// Returns the process-wide tracker slot (lazily loaded by `ensure_screen_time_loaded`).
#[must_use]
pub fn shared_screen_time() -> SharedScreenTime {
    static SLOT: OnceLock<SharedScreenTime> = OnceLock::new();
    Arc::clone(SLOT.get_or_init(|| Arc::new(Mutex::new(None))))
}

/// Keep recording focus changes while a modal flyout owns the dock's mutable
/// state. Resolve outside the lock, since the shell can pump nested messages.
pub fn record_foreground(hwnd: usize) -> bool {
    let now = std::time::Instant::now();
    let (date, seconds) = opentaskbar_widgets::screen_time::local_now();
    let idle = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
    let app = opentaskbar_platform::screen_time::resolve_foreground_app(hwnd).map(Into::into);
    let slot = shared_screen_time();
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(tracker) = guard.as_mut() else {
        return false;
    };
    let revision = tracker.pill_revision();
    tracker.on_foreground_change(app, now, date, seconds, idle);
    let changed = revision != tracker.pill_revision();
    drop(guard);
    changed
}

/// Flushes any pending Screen Time data (called on exit/shutdown, where the
/// process-wide tracker is never dropped).
pub fn flush_shared_screen_time() {
    let slot = shared_screen_time();
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    if let Some(tracker) = guard.as_mut() {
        let now = std::time::Instant::now();
        let (date, seconds) = opentaskbar_widgets::screen_time::local_now();
        let idle = opentaskbar_platform::screen_time::idle_millis().unwrap_or(0);
        tracker.on_foreground_change(None, now, date, seconds, idle);
        if let Err(err) = tracker.flush_now(now) {
            opentaskbar_core::log::warn(format!("Screen time: final save failed: {err}"));
        }
    }
}

pub const SCREEN_TIME_GLYPH_STR: &str = "\u{F738}";

/// Flyout panel width in DIPs.
pub const SCREEN_TIME_FLYOUT_WIDTH_DIPS: f32 = 356.0;

/// Localized full weekday name (`"Sunday"`..`"Saturday"`).
#[must_use]
pub fn weekday_full_label(weekday: u8) -> String {
    let key = match weekday % 7 {
        0 => "WeekdaySunday",
        1 => "WeekdayMonday",
        2 => "WeekdayTuesday",
        3 => "WeekdayWednesday",
        4 => "WeekdayThursday",
        5 => "WeekdayFriday",
        _ => "WeekdaySaturday",
    };
    loc::t(key).to_owned()
}

/// Localized full month name (`"January"`..`"December"`) for `month` (`1..=12`).
#[must_use]
pub fn month_full_label(month: u8) -> String {
    let key = match month {
        1 => "MonthJanuary",
        2 => "MonthFebruary",
        3 => "MonthMarch",
        4 => "MonthApril",
        5 => "MonthMay",
        6 => "MonthJune",
        7 => "MonthJuly",
        8 => "MonthAugust",
        9 => "MonthSeptember",
        10 => "MonthOctober",
        11 => "MonthNovember",
        _ => "MonthDecember",
    };
    loc::t(key).to_owned()
}

/// Formats a calendar date like `"Thursday, November 26"` via the active locale.
#[must_use]
pub fn format_day_date(date: CivilDate) -> String {
    let weekday = weekday_full_label(date.weekday());
    let month = month_full_label(date.month);
    let day = date.day.to_string();
    loc::t(loc::Key::ScreenTimeDayDateFormat.args(&[&weekday, &month, &day]))
}

#[derive(Default)]
pub(crate) struct ChipCache {
    key: Option<(CivilDate, u64, u64, &'static str)>,
    spec: Option<WidgetChipSpec>,
}

impl ChipCache {
    pub(crate) fn get(
        &mut self,
        tracker: Option<&ScreenTimeTracker>,
        today: CivilDate,
        icons: u64,
    ) -> WidgetChipSpec {
        let key = (
            today,
            tracker.map_or(0, ScreenTimeTracker::pill_revision),
            icons,
            loc::language(),
        );
        if self.key == Some(key)
            && let Some(spec) = &self.spec
        {
            return spec.clone();
        }
        let spec = build_screen_time_chip_spec(tracker, today, icons);
        self.key = Some(key);
        self.spec = Some(spec.clone());
        spec
    }
}

/// Builds the dock pill [`WidgetChipSpec::ScreenTime`] from an in-memory tracker
/// snapshot with zero disk I/O or Win32 blocking calls.
#[must_use]
pub fn build_screen_time_chip_spec(
    tracker: Option<&ScreenTimeTracker>,
    today: CivilDate,
    icon_revision: u64,
) -> WidgetChipSpec {
    let Some(tracker) = tracker else {
        return WidgetChipSpec::ScreenTime {
            total: format_screen_time_duration(0).into(),
            top_apps: Arc::default(),
            revision: icon_revision,
        };
    };
    chip_from_store(
        tracker.store(),
        today,
        tracker.pill_revision() ^ icon_revision.rotate_left(17),
    )
}

fn chip_from_store(store: &ScreenTimeStore, today: CivilDate, revision: u64) -> WidgetChipSpec {
    let total_secs = store.day_total_secs(today);
    let top_apps = store
        .top_apps_for_day(today, 3)
        .into_iter()
        .map(|app| {
            let icon = cached_app_icon(&app.exe_path, app.icon_spec.as_deref())
                .map(|raw| (raw.width, raw.height, raw.pixels));
            ScreenTimeChipApp {
                icon,
                exe_key: app.exe_key,
                display_name: app.display_name,
            }
        })
        .collect();
    WidgetChipSpec::ScreenTime {
        total: format_screen_time_duration(total_secs).into(),
        top_apps,
        revision,
    }
}

/// Builds the full [`FlyoutSpec`] for the Screen Time panel from `store` at `today`,
/// displaying `selected_day` (`0..7`, where `6` is `today`).
#[must_use]
pub fn build_screen_time_flyout(
    store: &ScreenTimeStore,
    today: CivilDate,
    selected_day: usize,
    tracking_enabled: bool,
) -> FlyoutSpec {
    let selected_idx = selected_day.min(6);
    let window = store.seven_day_window(today);
    let max_day_secs = window
        .iter()
        .map(|day| day.total_secs)
        .max()
        .unwrap_or(0)
        .max(1);
    let avg_secs = store.seven_day_average_secs(today);
    let average_ratio = if window.iter().any(|day| day.total_secs > 0) {
        (avg_secs as f32 / max_day_secs as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut days: [ScreenTimeDayBar; 7] = std::array::from_fn(|i| {
        let day = window[i];
        let ratio = if day.total_secs == 0 {
            0.0
        } else {
            (day.total_secs as f32 / max_day_secs as f32).clamp(0.0, 1.0)
        };

        let full_date = format_day_date(day.date);
        let duration_text = format_screen_time_duration(day.total_secs);
        ScreenTimeDayBar {
            accessible_name: format!("{full_date} · {duration_text}"),
            weekday_short: loc::weekday_short(loc::language(), day.date.weekday_sun0()),
            full_date,
            total_secs: day.total_secs,
            duration_text,
            ratio,
            is_today: i == 6,
        }
    });

    let selected_date = window[selected_idx].date;
    let selected_day_total_secs = window[selected_idx].total_secs;
    let today_total_secs = window[6].total_secs;
    let raw_apps = store.top_apps_for_day(selected_date, 5);
    let top_app_secs = raw_apps.first().map_or(0, |a| a.seconds).max(1);
    let apps: Vec<ScreenTimeAppRow> = raw_apps
        .into_iter()
        .map(|app| {
            let icon = cached_app_icon(&app.exe_path, app.icon_spec.as_deref()).map(|raw| {
                Arc::new(FlyoutIcon {
                    width: raw.width,
                    height: raw.height,
                    bgra: raw.pixels.clone(),
                })
            });

            let duration_text = format_screen_time_duration(app.seconds);
            ScreenTimeAppRow {
                accessible_name: format!("{} · {duration_text}", app.display_name),
                exe_key: app.exe_key,
                name: app.display_name,
                duration_text,
                seconds: app.seconds,
                ratio: (app.seconds as f32 / top_app_secs as f32).clamp(0.0, 1.0),
                icon,
            }
        })
        .collect();

    let avg_text = format_screen_time_duration(avg_secs);
    let footer = loc::t(loc::Key::ScreenTimeWeeklyFooter.arg(&avg_text));
    // Announce the seven-day average with the selected day, which has no
    // visible period badge of its own.
    days[selected_idx].accessible_name.push_str(" · ");
    days[selected_idx].accessible_name.push_str(&avg_text);
    let tracking_paused = !tracking_enabled;
    let header_badge = if tracking_paused {
        loc::t(loc::Key::WidgetDetailPaused)
    } else {
        loc::t(loc::Key::ScreenTimeSevenDays)
    };
    let empty_message = if tracking_paused {
        loc::t(loc::Key::ScreenTimeTrackingPaused)
    } else {
        loc::t(loc::Key::ScreenTimeNoActivity)
    };

    let panel = ScreenTimePanelSpec {
        header_title: loc::t(loc::Key::WidgetScreenTime).to_owned(),
        header_badge: header_badge.to_owned(),
        today_total_secs,
        today_total_text: format_screen_time_duration(today_total_secs),
        today_subtitle: loc::t(loc::Key::ScreenTimeAtPcToday).to_owned(),
        selected_day: selected_idx,
        selected_day_date: days[selected_idx].full_date.clone(),
        selected_day_total_secs,
        selected_day_total_text: days[selected_idx].duration_text.clone(),
        today_tag: loc::t(loc::Key::Today).to_owned(),
        apps,
        days,
        average_ratio,
        footer,
        empty_message: empty_message.to_owned(),
        tracking_paused,
    };

    FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: SCREEN_TIME_FLYOUT_WIDTH_DIPS,
        blocks: vec![FlyoutBlock::ScreenTimePanel(Box::new(panel))],
    }
}

type IconRequest = (String, Option<String>);

/// None means idle. A running worker drains new requests before retiring.
#[derive(Default)]
pub(crate) struct IconQueue(Mutex<Option<Vec<IconRequest>>>);

impl IconQueue {
    fn enqueue(&self, missing: Vec<IconRequest>) -> bool {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pending) = state.as_mut() {
            for request in missing {
                if !pending.contains(&request) {
                    pending.push(request);
                }
            }
            false
        } else {
            *state = Some(missing);
            true
        }
    }

    fn next_batch(&self) -> Option<Vec<IconRequest>> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let batch = state.take()?;
        if batch.is_empty() {
            return None;
        }
        *state = Some(Vec::new());
        drop(state);
        Some(batch)
    }
}

/// Collect missing shell and executable sources from the visible rows.
/// Resolve them on a single background worker,
/// waking the dock and open flyout when artwork becomes available.
pub(crate) fn prefetch_missing_icons(
    store: &ScreenTimeStore,
    date: CivilDate,
    limit: usize,
    queue: &Arc<IconQueue>,
    icon_rev: &Arc<AtomicU64>,
    live_update: &Arc<Mutex<Option<LiveUpdateHandle>>>,
    notify_ready: Option<NotifyDataReadyCallback>,
) {
    let missing: Vec<(String, Option<String>)> = store
        .top_apps_for_day(date, limit)
        .into_iter()
        .filter(|app| {
            cached_app_icon(&app.exe_path, app.icon_spec.as_deref()).is_none()
                && (!app.exe_path.is_empty() || app.icon_spec.is_some())
        })
        .map(|app| (app.exe_path, app.icon_spec))
        .collect();
    if missing.is_empty() || !queue.enqueue(missing) {
        return;
    }
    let pending = Arc::downgrade(queue);
    let icon_rev = Arc::clone(icon_rev);
    let live_update = Arc::clone(live_update);
    let spawn = std::thread::Builder::new()
        .name("screen-time-icons".to_owned())
        .spawn(move || {
            let mut extracted_any = false;
            while let Some(batch) = pending.upgrade().and_then(|queue| queue.next_batch()) {
                for (exe_path, icon_spec) in batch {
                    if pending.strong_count() == 0 {
                        return;
                    }
                    extracted_any |=
                        extract_app_icon_cached(&exe_path, icon_spec.as_deref()).is_some();
                }
            }
            if extracted_any && pending.strong_count() != 0 {
                icon_rev.fetch_add(1, Ordering::Relaxed);
                if let Ok(slot) = live_update.lock()
                    && let Some(handle) = slot.as_ref()
                {
                    handle.notify();
                }
                if let Some(cb) = notify_ready {
                    cb();
                }
            }
        });
    if spawn.is_err() {
        *queue
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

const SAMPLE_APPS: [(&str, &str); 6] = [
    ("notepad.exe", "Text Editor"),
    ("taskmgr.exe", "Task Manager"),
    ("cmd.exe", "Terminal"),
    ("charmap.exe", "Character Map"),
    ("regedit.exe", "Registry Editor"),
    ("mmc.exe", "Management Console"),
];

fn sample_path(file: &str) -> String {
    let mut root = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default());
    if file != "regedit.exe" {
        root.push("System32");
    }
    root.join(file).to_string_lossy().into_owned()
}

/// Warm real artwork before offscreen rendering. Settings previews stay cache-only.
pub fn warm_sample_icons() {
    for (file, _) in SAMPLE_APPS {
        opentaskbar_platform::icon_cache::warm_preview_executable(&sample_path(file));
    }
}

#[must_use]
pub fn sample_screen_time_chip_spec() -> WidgetChipSpec {
    let (store, today) = sample_store();
    chip_from_store(&store, today, 1)
}

#[must_use]
pub fn sample_screen_time_flyout_spec(selected_day: usize) -> FlyoutSpec {
    let (store, today) = sample_store();
    build_screen_time_flyout(&store, today, selected_day, true)
}

fn sample_store() -> (ScreenTimeStore, CivilDate) {
    let today = CivilDate {
        year: 2026,
        month: 11,
        day: 28,
    };
    let totals: [u64; 7] = [
        4 * 3600 + 5 * 60,  // Sun Nov 22: 4h 5m
        5 * 3600 + 42 * 60, // Mon Nov 23: 5h 42m
        6 * 3600 + 18 * 60, // Tue Nov 24: 6h 18m
        5 * 3600 + 12 * 60, // Wed Nov 25: 5h 12m
        4 * 3600 + 41 * 60, // Thu Nov 26: 4h 41m
        3 * 3600 + 54 * 60, // Fri Nov 27: 3h 54m
        4 * 3600 + 13 * 60, // Sat Nov 28 (Today): 4h 13m
    ];

    let mut store = ScreenTimeStore::default();
    for (key, name) in SAMPLE_APPS {
        store.apps.insert(
            key.to_owned(),
            opentaskbar_widgets::screen_time::StoredAppMeta {
                p: sample_path(key),
                n: name.to_owned(),
                i: None,
            },
        );
    }
    for (i, total) in totals.into_iter().enumerate() {
        let date = today.add_days(i as i64 - 6);
        let minutes = if i == 6 {
            [108, 72, 41, 20, 12, 0]
        } else {
            [52, 114, 15, 0, 24, 76]
        };
        let mut remaining = total;
        for (index, share) in minutes.into_iter().enumerate() {
            let seconds = if index == 5 {
                remaining
            } else {
                total * share / if i == 6 { 253 } else { 281 }
            };
            store.add_seconds(date, SAMPLE_APPS[index].0, seconds);
            remaining -= seconds;
        }
    }
    (store, today)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_views_use_the_dock_artwork_for_each_executable() {
        warm_sample_icons();
        let (store, today) = sample_store();
        let WidgetChipSpec::ScreenTime { top_apps, .. } = chip_from_store(&store, today, 0) else {
            panic!()
        };
        assert_eq!(top_apps.len(), 3);
        for app in top_apps.iter() {
            let path = &store.apps[&app.exe_key].p;
            let expected = opentaskbar_platform::icon_cache::lookup_memory_cached(
                path,
                opentaskbar_platform::icon_cache::ICON_PX,
            );
            assert_eq!(
                app.icon.as_ref().map(|(_, _, pixels)| pixels.as_ref()),
                expected.as_ref().map(|(_, _, pixels)| pixels.as_slice())
            );
        }
        for day in [6, 4] {
            let spec = build_screen_time_flyout(&store, today, day, true);
            let FlyoutBlock::ScreenTimePanel(panel) = &spec.blocks[0] else {
                panic!()
            };
            for row in &panel.apps {
                let path = &store.apps[&row.exe_key].p;
                let expected = opentaskbar_platform::icon_cache::lookup_memory_cached(
                    path,
                    opentaskbar_platform::icon_cache::ICON_PX,
                );
                assert_eq!(
                    row.icon.as_ref().map(|icon| &icon.bgra[..]),
                    expected.as_ref().map(|(_, _, pixels)| pixels.as_slice())
                );
            }
        }
    }

    #[test]
    fn icon_worker_drains_day_switches_before_retiring() {
        let queue = IconQueue::default();
        let today = ("today.exe".to_owned(), None);
        let past = ("past.exe".to_owned(), None);
        assert!(queue.enqueue(vec![today.clone()]));
        assert_eq!(queue.next_batch(), Some(vec![today.clone()]));
        assert!(!queue.enqueue(vec![past.clone()]));
        assert!(!queue.enqueue(vec![past.clone()]));
        assert_eq!(queue.next_batch(), Some(vec![past]));
        assert_eq!(queue.next_batch(), None);
        assert!(queue.enqueue(vec![today]));
    }

    #[test]
    fn selected_day_announces_average_and_seven_day_badge() {
        let (store, today) = sample_store();
        let average = format_screen_time_duration(store.seven_day_average_secs(today));
        let spec = build_screen_time_flyout(&store, today, 4, true);
        let FlyoutBlock::ScreenTimePanel(panel) = &spec.blocks[0] else {
            panic!()
        };
        assert_eq!(panel.header_badge, loc::t(loc::Key::ScreenTimeSevenDays));
        assert!(panel.days[4].accessible_name.contains(&average));
        assert_eq!(panel.apps.len(), 5);
    }

    #[test]
    fn unchanged_screen_time_pill_shares_its_label_and_icon_array() {
        let mut cache = ChipCache::default();
        let day = CivilDate::new(2026, 11, 28);
        let WidgetChipSpec::ScreenTime {
            total, top_apps, ..
        } = cache.get(None, day, 0)
        else {
            unreachable!()
        };
        let WidgetChipSpec::ScreenTime {
            total: next,
            top_apps: others,
            ..
        } = cache.get(None, day, 0)
        else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&total, &next));
        assert!(Arc::ptr_eq(&top_apps, &others));
        let WidgetChipSpec::ScreenTime { revision, .. } = cache.get(None, day, 1) else {
            unreachable!()
        };
        assert_eq!(revision, 1);
    }
}
