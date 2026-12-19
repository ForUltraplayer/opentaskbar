//! Screen Time widget adapter: builds dock chip specs, live flyout specs,
//! localized date/duration formatting, async icon prefetching, and deterministic
//! sample fixtures for Settings previews and visual verification.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use opentaskbar_core::i18n as loc;
use opentaskbar_platform::screen_time::{cached_app_icon, extract_app_icon_cached};
use opentaskbar_ui::chip_spec::{ScreenTimeChipApp, WidgetChipSpec};
use opentaskbar_ui::flyout::{
    FlyoutBlock, FlyoutIcon, FlyoutSpec, LiveUpdateHandle, ScreenTimeAppRow, ScreenTimeDayBar,
    ScreenTimePanelSpec, format_screen_time_duration,
};
use opentaskbar_widgets::screen_time::{CivilDate, ScreenTimeStore, ScreenTimeTracker};

use crate::{BoolFlightGuard, NotifyDataReadyCallback};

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
    loc::t(key)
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
    loc::t(key)
}

/// Formats a calendar date like `"Thursday, November 26"` via the active locale.
#[must_use]
pub fn format_day_date(date: CivilDate) -> String {
    let weekday = weekday_full_label(date.weekday());
    let month = month_full_label(date.month);
    let day = date.day.to_string();
    loc::t_fmt("ScreenTimeDayDateFormat", &[&weekday, &month, &day])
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
    let store = tracker.store();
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
        revision: tracker.pill_revision() ^ icon_revision.rotate_left(17),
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

    let days: [ScreenTimeDayBar; 7] = std::array::from_fn(|i| {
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
                    bgra: raw.pixels.to_vec(),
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
    let footer = loc::t_fmt("ScreenTimeWeeklyFooter", &[&avg_text]);
    let tracking_paused = !tracking_enabled;
    let header_badge = if tracking_paused {
        loc::t("WidgetDetailPaused")
    } else {
        loc::t("ScreenTimeSevenDays")
    };
    let empty_message = if tracking_paused {
        loc::t("ScreenTimeTrackingPaused")
    } else {
        loc::t("ScreenTimeNoActivity")
    };

    let panel = ScreenTimePanelSpec {
        header_title: loc::t("WidgetScreenTime"),
        header_badge,
        today_total_secs,
        today_total_text: format_screen_time_duration(today_total_secs),
        today_subtitle: loc::t("ScreenTimeAtPcToday"),
        selected_day: selected_idx,
        selected_day_date: days[selected_idx].full_date.clone(),
        selected_day_total_secs,
        selected_day_total_text: days[selected_idx].duration_text.clone(),
        today_tag: loc::t("Today"),
        apps,
        days,
        average_ratio,
        footer,
        empty_message,
        tracking_paused,
    };

    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: SCREEN_TIME_FLYOUT_WIDTH_DIPS,
        blocks: vec![FlyoutBlock::ScreenTimePanel(Box::new(panel))],
    }
}

/// Collects `(exe_key, exe_path, aumid)` entries from `store` whose icon is not
/// yet in the platform cache and extracts them on a single coalesced worker
/// thread, bumping `icon_rev` and waking the dock + open flyout on completion.
pub fn prefetch_missing_icons(
    store: &ScreenTimeStore,
    date: CivilDate,
    limit: usize,
    in_flight: &Arc<AtomicBool>,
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
    if missing.is_empty() {
        return;
    }
    if in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let in_flight_worker = Arc::clone(in_flight);
    let icon_rev = Arc::clone(icon_rev);
    let live_update = Arc::clone(live_update);
    let spawn = std::thread::Builder::new()
        .name("screen-time-icons".to_owned())
        .spawn(move || {
            let guard = BoolFlightGuard {
                in_flight: in_flight_worker,
            };
            let mut extracted_any = false;
            for (exe_path, icon_spec) in missing {
                if extract_app_icon_cached(&exe_path, icon_spec.as_deref()).is_some() {
                    extracted_any = true;
                }
            }
            drop(guard);
            if extracted_any {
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
        in_flight.store(false, Ordering::Release);
    }
}

/// Deterministic preview chip spec for Settings cards and visual verification
/// (uses synthetic geometric icons and brand-free app labels).
#[must_use]
pub fn sample_screen_time_chip_spec() -> WidgetChipSpec {
    WidgetChipSpec::ScreenTime {
        total: format_screen_time_duration(4 * 3600 + 13 * 60).into(),
        top_apps: Arc::from([
            ScreenTimeChipApp {
                exe_key: "sample-editor.exe".to_owned(),
                display_name: "Code Editor".to_owned(),
                icon: Some(bgra_to_arc_icon(synthetic_badge_icon(
                    opentaskbar_design::LIGHT.widget_blue,
                    0,
                ))),
            },
            ScreenTimeChipApp {
                exe_key: "sample-browser.exe".to_owned(),
                display_name: "Web Browser".to_owned(),
                icon: Some(bgra_to_arc_icon(synthetic_badge_icon(
                    opentaskbar_design::LIGHT.success,
                    1,
                ))),
            },
            ScreenTimeChipApp {
                exe_key: "sample-terminal.exe".to_owned(),
                display_name: "Terminal".to_owned(),
                icon: Some(bgra_to_arc_icon(synthetic_badge_icon(
                    opentaskbar_design::LIGHT.warning,
                    2,
                ))),
            },
        ]),
        revision: 1,
    }
}

/// Deterministic 7-day sample flyout spec for screenshot verification
/// (`selected_day` in `0..7`, where `6` is today and `4` is Thursday, November 26).
#[must_use]
pub fn sample_screen_time_flyout_spec(selected_day: usize) -> FlyoutSpec {
    let today = CivilDate {
        year: 2026,
        month: 11,
        day: 28,
    };
    let selected_idx = selected_day.min(6);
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
    let apps = [
        (
            "editor",
            "Code Editor",
            opentaskbar_design::LIGHT.widget_blue,
        ),
        ("browser", "Web Browser", opentaskbar_design::LIGHT.success),
        ("terminal", "Terminal", opentaskbar_design::LIGHT.warning),
        ("music", "Music Player", opentaskbar_design::LIGHT.danger),
        ("notes", "Notes", opentaskbar_design::LIGHT.widget_accent),
        ("studio", "Design Studio", opentaskbar_design::LIGHT.accent),
    ];
    for (key, name, _) in apps {
        store.apps.insert(
            key.to_owned(),
            opentaskbar_widgets::screen_time::StoredAppMeta {
                p: String::new(),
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
            store.add_seconds(date, apps[index].0, seconds);
            remaining -= seconds;
        }
    }
    let mut spec = build_screen_time_flyout(&store, today, selected_idx, true);
    if let FlyoutBlock::ScreenTimePanel(panel) = &mut spec.blocks[0] {
        for row in &mut panel.apps {
            if let Some(index) = apps.iter().position(|app| app.0 == row.exe_key) {
                let (width, height, bgra) = synthetic_badge_icon(apps[index].2, index as u8);
                row.icon = Some(Arc::new(FlyoutIcon {
                    width,
                    height,
                    bgra,
                }));
            }
        }
    }
    spec
}

fn bgra_to_arc_icon((width, height, bgra): (u32, u32, Vec<u8>)) -> (u32, u32, Arc<[u8]>) {
    (width, height, Arc::from(bgra))
}

/// Generates a crisp anti-aliased 32x32 straight-BGRA32 rounded squircle badge
/// with a distinct geometric emblem (zero external assets or brand marks).
fn synthetic_badge_icon(rgb: (u8, u8, u8), emblem: u8) -> (u32, u32, Vec<u8>) {
    let size = 32u32;
    let mut bgra = vec![0u8; (size * size * 4) as usize];
    let half = size as f32 * 0.5;
    let corner_r = 7.5_f32;
    let box_half = half - 1.5;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - half;
            let py = y as f32 + 0.5 - half;
            // Signed distance to a rounded square centered at the origin.
            let qx = px.abs() - (box_half - corner_r);
            let qy = py.abs() - (box_half - corner_r);
            let outside = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - corner_r;
            let cov = (0.5 - outside).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            // Subtle top-to-bottom sheen inside the rounded icon tile.
            let grad = 1.0 - (y as f32 / size as f32) * 0.20;
            let mut r = (f32::from(rgb.0) * grad).clamp(0.0, 255.0);
            let mut g = (f32::from(rgb.1) * grad).clamp(0.0, 255.0);
            let mut b = (f32::from(rgb.2) * grad).clamp(0.0, 255.0);

            // Simple crisp white geometric emblem per icon index.
            let on_emblem = match emblem % 6 {
                // Stacked horizontal code bars
                0 => {
                    (py.abs() <= 1.2 && px.abs() <= 7.0)
                        || ((py + 4.8).abs() <= 1.2 && (-7.0..=3.5).contains(&px))
                        || ((py - 4.8).abs() <= 1.2 && (-3.5..=7.0).contains(&px))
                }
                // Compass ring + center dot
                1 => {
                    let dist = px.hypot(py);
                    (5.2..=7.5).contains(&dist) || dist <= 2.3
                }
                // Chevron prompt + underscore
                2 => {
                    let chevron =
                        (-6.5..=-0.5).contains(&px) && ((px + 6.5 - py.abs()).abs() <= 1.6);
                    let bar = (py - 4.5).abs() <= 1.2 && (0.5..=6.5).contains(&px);
                    chevron || bar
                }
                // Three vertical equalizer bars
                3 => {
                    ((px + 5.0).abs() <= 1.5 && py.abs() <= 4.5)
                        || (px.abs() <= 1.5 && py.abs() <= 7.2)
                        || ((px - 5.0).abs() <= 1.5 && py.abs() <= 5.5)
                }
                // Document lines
                4 => {
                    ((-6.0..=6.0).contains(&px)
                        && ((py + 5.0).abs() <= 1.1 || (py + 1.0).abs() <= 1.1))
                        || ((-6.0..=2.5).contains(&px) && (py - 3.2).abs() <= 1.1)
                }
                // Diamond prism
                _ => {
                    let manhattan = px.abs() + py.abs();
                    (5.0..=7.8).contains(&manhattan) || manhattan <= 2.4
                }
            };
            if on_emblem {
                r = r * 0.12 + 255.0 * 0.88;
                g = g * 0.12 + 255.0 * 0.88;
                b = b * 0.12 + 255.0 * 0.88;
            }

            let idx = ((y * size + x) * 4) as usize;
            bgra[idx] = b.round() as u8;
            bgra[idx + 1] = g.round() as u8;
            bgra[idx + 2] = r.round() as u8;
            bgra[idx + 3] = (cov * 255.0).round() as u8;
        }
    }
    (size, size, bgra)
}

#[cfg(test)]
mod tests {
    use super::*;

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
