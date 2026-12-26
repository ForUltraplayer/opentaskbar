//! Data of the opt-in dock chip looks.
//!
//! Everything here is read from state the original chip already keeps: a look never adds
//! a query, and a share the widget cannot know stays empty.

use crate::chips::{crypto_spec, currency_spec, stock_market_spec};
use crate::*;
use opentaskbar_core::settings::{ChipLook, ChipLookFamily};
use opentaskbar_ui::atmosphere::CaffeineMood;
use opentaskbar_ui::chip_look::{
    ChipLookData, QuoteMove, TimerKind, TimerState, permille, trend_points,
};
use opentaskbar_ui::chip_marks::MarkTone;

mod analytics;
mod developer;
mod personal;
mod social;

/// Minutes before a prayer at which its chip changes tone.
const PRAYER_SOON_MIN: u16 = 15;
/// Seconds before the end at which a countdown changes tone.
const COUNTDOWN_ENDING_SECS: u64 = 60;
/// Charge at which the original battery chip turns red as well.
const BATTERY_LOW_PERCENT: u32 = 25;

/// Look data of the chips whose original spec already holds every value they show.
#[must_use]
pub fn control_look_data(base: &WidgetChipSpec) -> Option<ChipLookData> {
    let text = |key: loc::Key| loc::t(key).to_owned();
    let share = |percent: u32| Some(permille(percent as f32 / 100.0));
    Some(match base {
        WidgetChipSpec::BatteryLiquid { present: false, .. } => ChipLookData::Level {
            glyph: '\u{E83E}',
            value: text(loc::Key::BatteryAc),
            caption: text(loc::Key::WidgetDetailNoBattery),
            share: None,
            tone: MarkTone::Muted,
            battery: true,
        },
        WidgetChipSpec::BatteryLiquid {
            percent, charging, ..
        } => {
            let (glyph, caption, tone) = if *charging {
                ('\u{E945}', loc::Key::Charging, MarkTone::Accent)
            } else if *percent <= BATTERY_LOW_PERCENT {
                ('\u{E851}', loc::Key::ChipLookBatteryLow, MarkTone::Alert)
            } else {
                ('\u{E83F}', loc::Key::WidgetDetailOnBattery, MarkTone::Good)
            };
            ChipLookData::Level {
                glyph,
                value: format_percent(*percent),
                caption: text(caption),
                share: share(*percent),
                tone,
                battery: true,
            }
        }
        WidgetChipSpec::Audio { volume, muted } => {
            let volume = *volume;
            let (glyph, value, level, tone) = if *muted {
                let label = text(loc::Key::WidgetDetailMuted);
                ('\u{E74F}', label, 0, MarkTone::Alert)
            } else {
                let (glyph, tone) = match volume {
                    0 => ('\u{E74F}', MarkTone::Muted),
                    1..50 => ('\u{E993}', MarkTone::Accent),
                    _ => ('\u{E995}', MarkTone::Accent),
                };
                (glyph, format_percent(volume), volume, tone)
            };
            ChipLookData::Level {
                glyph,
                value,
                caption: String::new(),
                share: share(level),
                tone,
                battery: false,
            }
        }
        WidgetChipSpec::Brightness {
            percent,
            monitor_count,
            linked,
            show_percent,
        } => ChipLookData::Level {
            glyph: '\u{E706}',
            value: match percent {
                Some(_) if !show_percent => String::new(),
                Some(percent) => format_percent(u32::from(*percent)),
                None => "–".to_owned(),
            },
            caption: match monitor_count {
                0 => String::new(),
                count if *linked && *count > 1 => {
                    format!("{count} · {}", loc::t(loc::Key::BrightnessLinked))
                }
                // The plural sentence does not fit a single display.
                1 => "1".to_owned(),
                count => loc::t(loc::Key::BrightnessDisplayCount.arg(&count.to_string())),
            },
            share: percent.and_then(|percent| share(u32::from(percent))),
            tone: if percent.is_some() {
                MarkTone::Warn
            } else {
                MarkTone::Muted
            },
            battery: false,
        },
        WidgetChipSpec::QuickSettings { pills, order } => ChipLookData::Controls {
            on: pills.each_ref().map(|(_, on)| *on),
            order: *order,
            labels: [
                text(loc::Key::WiFi),
                "BT".to_owned(),
                text(loc::Key::ChipLookNightShort),
            ],
        },
        WidgetChipSpec::Keyboard { code, display_name } => ChipLookData::Layout {
            code: code.clone(),
            name: display_name.clone(),
        },
        WidgetChipSpec::Awake {
            mood,
            label,
            remaining,
            keep_display,
        } => {
            let active = mood.is_active();
            let label = (*label).to_owned();
            ChipLookData::Awake {
                active,
                value: match remaining {
                    Some(remaining) if active => remaining.clone(),
                    _ => label,
                },
                status: text(if active {
                    loc::Key::WidgetDetailOn
                } else {
                    loc::Key::WidgetDetailOff
                }),
                detail: text(match (active, keep_display) {
                    (false, _) => loc::Key::WidgetDetailOff,
                    (true, true) => loc::Key::ChipLookDisplayOn,
                    (true, false) => loc::Key::AwakeSystemOnly,
                }),
                until: None,
                share: None,
                tone: match mood {
                    CaffeineMood::Off => MarkTone::Muted,
                    CaffeineMood::ActiveTimed => MarkTone::Warn,
                    CaffeineMood::ActiveIndefinite => MarkTone::Alert,
                },
            }
        }
        WidgetChipSpec::Screenshot {
            region_label,
            window_label,
            fullscreen_label,
        } => ChipLookData::Capture(
            [region_label, window_label, fullscreen_label].map(|label| (*label).to_owned()),
        ),
        _ => return None,
    })
}

/// Change text and direction of a quote. A change that rounds to zero has no sign.
fn quote_change(change: Option<String>, percent: Option<f64>) -> (Option<String>, QuoteMove) {
    let movement = QuoteMove::from_percent(percent);
    let change = match movement {
        QuoteMove::Unknown => None,
        QuoteMove::Flat => change.map(|text| text.trim_start_matches(['+', '−']).to_owned()),
        QuoteMove::Up | QuoteMove::Down => change,
    };
    (change, movement)
}

/// Fills chip `id` with sample values for a settings preview when it has no data yet.
/// Whatever the widget reported, zeros included, is shown as it is; only notes, tasks,
/// files, clips, emails and user-created widgets always show samples.
pub fn fill_look_sample(spec: &mut WidgetChipSpec, id: &str, settings: &DockSettings) {
    fill_look_sample_inner(spec, id, settings, false);
}

/// Preview Studio variant of [`fill_look_sample`] that also populates unconfigured
/// developer widgets so non-original looks match their populated original pills.
pub fn fill_preview_look_sample(spec: &mut WidgetChipSpec, id: &str, settings: &DockSettings) {
    fill_look_sample_inner(spec, id, settings, true);
}

fn fill_look_sample_inner(
    spec: &mut WidgetChipSpec,
    id: &str,
    settings: &DockSettings,
    include_unconfigured_dev: bool,
) {
    fill_quote_sample(spec, settings);
    if include_unconfigured_dev {
        developer::fill_sample_for_preview(spec, id, settings);
    } else {
        developer::fill_sample(spec, id, settings);
    }
    analytics::fill_sample(spec, id);
    social::fill_sample(spec);
    personal::fill_sample(spec, id, settings);
    if let WidgetChipSpec::Styled { data, .. } = spec
        && let ChipLookData::Layout { code, name } = data
        && (code.is_empty() || code == "–")
    {
        "EN".clone_into(code);
        "English (US)".clone_into(name);
    }
}

/// Shared deterministic sample metrics for web analytics previews.
pub use analytics::sample_metrics as analytics_sample_metrics;

/// Replaces the user's notes, tasks, files, clips and emails on an original chip with
/// samples for a settings preview.
pub fn fill_personal_sample(spec: &mut WidgetChipSpec, id: &str, settings: &DockSettings) {
    // The card of a user-created widget shows what the widget draws right now.
    if !matches!(spec, WidgetChipSpec::Custom { .. }) {
        personal::fill_sample(spec, id, settings);
    }
}

/// Fills a finance chip that has no price yet with sample values for a settings preview.
/// A chip with a price, even an incomplete one, is left as reported.
pub fn fill_quote_sample(spec: &mut WidgetChipSpec, settings: &DockSettings) {
    const CHANGE: f64 = 1.24;
    const HISTORY: [f64; 12] = [4.0, 5.0, 4.5, 6.0, 5.5, 5.0, 6.5, 7.5, 7.0, 8.5, 8.0, 9.5];
    let sample_change = || Some(crate::stock_market::format_stock_percent(CHANGE));
    match spec {
        WidgetChipSpec::Currency {
            rate: rate @ None,
            change,
            change_positive,
            stale,
            ..
        } => {
            *rate = Some(crate::currency::format_rate(1.2345));
            if settings.currency_show_change() {
                *change = sample_change();
            }
            (*change_positive, *stale) = (true, false);
        }
        WidgetChipSpec::Crypto {
            price: price @ None,
            change,
            change_positive,
            stale,
            ..
        } => {
            let quote = settings.crypto_quote();
            *price = Some(crate::crypto::format_quote_price(2480.5, &quote));
            *change = sample_change();
            (*change_positive, *stale) = (true, false);
        }
        WidgetChipSpec::StockMarket {
            price: price @ None,
            change,
            change_positive,
            stale,
            ..
        } => {
            *price = Some(crate::stock_market::format_price(138.6));
            *change = sample_change();
            (*change_positive, *stale) = (true, false);
        }
        WidgetChipSpec::Styled {
            base,
            data:
                ChipLookData::Quote {
                    price: price @ None,
                    change,
                    movement,
                    trend,
                    stale,
                    ..
                },
            ..
        } => {
            fill_quote_sample(base, settings);
            if let WidgetChipSpec::Currency {
                rate: sample,
                change: sample_change,
                ..
            }
            | WidgetChipSpec::Crypto {
                price: sample,
                change: sample_change,
                ..
            }
            | WidgetChipSpec::StockMarket {
                price: sample,
                change: sample_change,
                ..
            } = &**base
            {
                price.clone_from(sample);
                change.clone_from(sample_change);
                *movement = QuoteMove::from_percent(change.is_some().then_some(CHANGE));
                *trend = trend_points(HISTORY);
                *stale = false;
            }
        }
        _ => {}
    }
}

fn timer_label(state: TimerState) -> String {
    loc::t(match state {
        TimerState::Ready => loc::Key::StopwatchStateReady,
        TimerState::Running | TimerState::Ending => loc::Key::StopwatchStateRunning,
        TimerState::Paused => loc::Key::StopwatchStatePaused,
        TimerState::Done => loc::Key::CountdownFinished,
    })
    .to_owned()
}

fn countdown_state(running: bool, remaining: u64, total: u64) -> TimerState {
    match (running, remaining) {
        (true, remaining) if remaining <= COUNTDOWN_ENDING_SECS => TimerState::Ending,
        (true, _) => TimerState::Running,
        (false, 0) if total > 0 => TimerState::Done,
        (false, remaining) if remaining < total => TimerState::Paused,
        (false, _) => TimerState::Ready,
    }
}

/// Elapsed part of the minute a stopwatch is in.
fn minute_share(secs: u64, centis: u32) -> Option<u16> {
    Some(permille(
        ((secs % 60) as f32 + centis as f32 / 100.0) / 60.0,
    ))
}

/// Wall clock time `left` seconds after `now`, both counted from midnight.
pub fn clock_after(now: u32, left: u64, clock_24_hour: bool) -> String {
    const DAY_MINUTES: u64 = 24 * 60;
    let minute = (u64::from(now) + left + 30) / 60 % DAY_MINUTES;
    telemetry::format_world_time((minute / 60) as u8, (minute % 60) as u8, clock_24_hour)
}

fn share_left(remaining: u64, total: u64) -> Option<u16> {
    (total > 0).then(|| permille(remaining as f32 / total as f32))
}

impl WidgetRuntime {
    /// Chip of a dock widget in the look chosen for it.
    pub fn chip_spec(&self, id: &str, settings: &DockSettings, is_dark: bool) -> WidgetChipSpec {
        let look = settings.chip_look(id);
        if look.is_original() {
            return self.original_chip_spec(id, settings, is_dark);
        }
        let family = ChipLookFamily::for_widget(id);
        if family == Some(ChipLookFamily::Quote)
            && let Some((base, data)) = self.quote_chip(id, settings, look)
        {
            return WidgetChipSpec::Styled {
                base: Box::new(base),
                look,
                data,
            };
        }
        let base = self.original_chip_spec(id, settings, is_dark);
        match family.and_then(|family| self.chip_look_data(id, family, settings, &base)) {
            Some(data) => WidgetChipSpec::Styled {
                base: Box::new(base),
                look,
                data,
            },
            None => base,
        }
    }

    fn chip_look_data(
        &self,
        id: &str,
        family: ChipLookFamily,
        settings: &DockSettings,
        base: &WidgetChipSpec,
    ) -> Option<ChipLookData> {
        match (family, base) {
            (ChipLookFamily::Pulls, _) if canonical_widget_id(id) == "githubactivity" => Some(
                developer::activity_look(&self.github_activity_display_for_id(id)),
            ),
            (
                ChipLookFamily::Pulls
                | ChipLookFamily::Contributions
                | ChipLookFamily::Stars
                | ChipLookFamily::Delivery
                | ChipLookFamily::Issues
                | ChipLookFamily::Project
                | ChipLookFamily::Solved,
                _,
            ) => developer::account_look_data(id, settings),
            (ChipLookFamily::Traffic | ChipLookFamily::DailyTraffic, _) => {
                self.traffic_look_data(id, settings)
            }
            (ChipLookFamily::Stream, _) => self.stream_look_data(id, settings),
            (
                ChipLookFamily::Notes
                | ChipLookFamily::Tasks
                | ChipLookFamily::Files
                | ChipLookFamily::Clips
                | ChipLookFamily::Mail
                | ChipLookFamily::Custom,
                base,
            ) => self.personal_look_data(id, family, settings, base),
            (ChipLookFamily::Audience | ChipLookFamily::AudiencePair, _) => {
                self.audience_look_data(base)
            }
            (ChipLookFamily::Repo, _) => Some(developer::repo_look(
                &self.git_status_display_for_id(id),
                settings,
            )),
            (ChipLookFamily::Progress, WidgetChipSpec::DayProgress { ratio, percent, .. }) => {
                let detail = self.day_progress_detail();
                let days = |days: u32| {
                    loc::t(loc::Key::PeriodProgressRemainingDays.arg(&days.to_string()))
                };
                let (unit, left) = match canonical_widget_id(id) {
                    "dayprogress" => (
                        loc::Key::DayProgressUnit,
                        loc::t(
                            loc::Key::DayProgressRemaining.arg(&detail.remaining_hours.to_string()),
                        ),
                    ),
                    "weekprogress" => (
                        loc::Key::WeekProgressUnit,
                        days(detail.week_remaining_days()),
                    ),
                    "monthprogress" => (
                        loc::Key::MonthProgressUnit,
                        days(detail.month_remaining_days()),
                    ),
                    _ => (
                        loc::Key::YearProgressUnit,
                        days(detail.year_remaining_days()),
                    ),
                };
                Some(ChipLookData::Period {
                    percent: percent.clone(),
                    unit: loc::t(unit).to_owned(),
                    left,
                    share: permille(*ratio),
                })
            }
            (
                ChipLookFamily::WorldClock,
                WidgetChipSpec::WorldClock {
                    code,
                    city,
                    time,
                    utc_offset,
                    is_night,
                    ..
                },
            ) => {
                let now = self.live_city_time(self.worldclock_chip_city(id, settings));
                Some(ChipLookData::City {
                    code: code.clone(),
                    city: city.clone(),
                    time: time.clone(),
                    utc: utc_offset.clone(),
                    night: *is_night,
                    minute: Some(u16::from(now.hour) * 60 + u16::from(now.minute)),
                })
            }
            (
                ChipLookFamily::Prayer,
                WidgetChipSpec::Prayer {
                    available,
                    next_name,
                    next_time,
                    countdown,
                    city,
                    status,
                    ..
                },
            ) => {
                let moment = self.prayer_moment_for(id, settings);
                Some(match (available, countdown) {
                    (true, Some(countdown)) => ChipLookData::Prayer {
                        name: next_name.clone(),
                        time: next_time.clone(),
                        countdown: countdown.clone(),
                        city: city.clone(),
                        share: moment.and_then(|m| m.progress).map(permille),
                        soon: moment.is_some_and(|m| m.remaining_min <= PRAYER_SOON_MIN),
                    },
                    _ => ChipLookData::Notice(status.clone().unwrap_or_default()),
                })
            }
            (ChipLookFamily::Stopwatch, WidgetChipSpec::Timed { running, text, .. }) => {
                let state = if *running {
                    TimerState::Running
                } else if self.stopwatch_secs == 0 && self.stopwatch_cs == 0 {
                    TimerState::Ready
                } else {
                    TimerState::Paused
                };
                Some(ChipLookData::Timer {
                    kind: TimerKind::Stopwatch,
                    state,
                    time: text.clone(),
                    total: None,
                    share: minute_share(self.stopwatch_secs, self.stopwatch_cs),
                    label: timer_label(state),
                    laps: match self.stopwatch_laps.len() {
                        0 => String::new(),
                        laps => loc::t(loc::Key::StopwatchLapCount.arg(&laps.to_string())),
                    },
                    sessions: None,
                })
            }
            (ChipLookFamily::Countdown, WidgetChipSpec::Timed { running, text, .. }) => {
                let (remaining, total) = (self.countdown_remaining_secs, self.countdown_total_secs);
                let state = countdown_state(*running, remaining, total);
                Some(ChipLookData::Timer {
                    kind: TimerKind::Countdown,
                    state,
                    time: text.clone(),
                    total: (total > 0).then(|| format_mm_secs(total)),
                    share: share_left(remaining, total),
                    label: timer_label(state),
                    laps: String::new(),
                    sessions: None,
                })
            }
            (ChipLookFamily::Focus, WidgetChipSpec::Timed { running, text, .. }) => {
                let session = self.focus.snapshot();
                // Long breaks have their own length, so the phase reports its real total.
                let total = session.phase_duration_secs();
                let state = if *running {
                    TimerState::Running
                } else if session.remaining_secs >= total {
                    TimerState::Ready
                } else {
                    TimerState::Paused
                };
                let (kind, phase) = match session.phase {
                    FocusPhase::Focus => (TimerKind::Focus, loc::Key::Focus),
                    FocusPhase::Break => (TimerKind::Break, loc::Key::Break),
                };
                Some(ChipLookData::Timer {
                    kind,
                    state,
                    time: text.clone(),
                    total: Some(format_mm_secs(total)),
                    share: share_left(session.remaining_secs, total),
                    label: loc::t(phase).to_owned(),
                    laps: String::new(),
                    sessions: Some(session.round_progress()),
                })
            }
            (ChipLookFamily::Awake, base) => {
                let mut data = control_look_data(base)?;
                if let ChipLookData::Awake {
                    active: true,
                    until,
                    share,
                    ..
                } = &mut data
                {
                    let session = self.awake.snapshot(settings, std::time::Instant::now());
                    // Whole minutes, so the fill moves no more often than the text does.
                    *share = session.remaining_secs.zip(session.preset_minutes).and_then(
                        |(left, minutes)| {
                            let left = left.div_ceil(60) as f32;
                            (minutes > 0).then(|| permille(left / minutes as f32))
                        },
                    );
                    *until = session.remaining_secs.map(|left| {
                        let now = opentaskbar_widgets::screen_time::local_now().1;
                        clock_after(now, left, settings.clock_24_hour)
                    });
                }
                Some(data)
            }
            (_, base) => control_look_data(base),
        }
    }

    /// Original chip and price data of a currency, crypto or stock widget. Both come from one
    /// reading of its cache, and the history is copied only for the look that draws it.
    fn quote_chip(
        &self,
        id: &str,
        settings: &DockSettings,
        look: ChipLook,
    ) -> Option<(WidgetChipSpec, ChipLookData)> {
        let with_history = look == ChipLook::Trend;
        let points = |history: &[Option<f32>]| {
            if with_history {
                trend_points(history.iter().flatten().map(|value| f64::from(*value)))
            } else {
                Vec::new()
            }
        };
        Some(match canonical_widget_id(id) {
            "currency" => {
                let display = self.currency_widget_display(id, settings);
                let (change, movement) =
                    quote_change(display.change.clone(), display.change_percent);
                let data = ChipLookData::Quote {
                    glyph: '\u{E8AB}',
                    symbol: display.pair.clone(),
                    price: display.rate.clone(),
                    change,
                    movement,
                    trend: points(&display.history),
                    stale: display.stale,
                    status: loc::t(display.status_key).to_owned(),
                };
                (currency_spec(display), data)
            }
            "crypto" => {
                let display =
                    crypto_display_for_widget_from_shared(&self.crypto, id, settings, with_history);
                let (change, movement) =
                    quote_change(display.change.clone(), display.change_percent);
                let data = ChipLookData::Quote {
                    glyph: '\u{E945}',
                    symbol: display.symbol.clone(),
                    price: display.price.clone(),
                    change,
                    movement,
                    trend: points(&display.history),
                    stale: display.stale,
                    status: loc::t(display.status_key).to_owned(),
                };
                (crypto_spec(display), data)
            }
            "stockmarket" => {
                let display = self.stock_market_widget_display(id, settings, with_history);
                let (change, movement) =
                    quote_change(display.change.clone(), display.change_percent);
                let data = ChipLookData::Quote {
                    glyph: '\u{E9D9}',
                    symbol: display.symbol.clone(),
                    price: display.price.clone(),
                    change,
                    movement,
                    trend: trend_points(display.candles.iter().map(|candle| candle.close)),
                    stale: display.stale,
                    status: loc::t(display.status_key).to_owned(),
                };
                (stock_market_spec(display), data)
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::ChipLook;

    const WIDGETS: [&str; 51] = [
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
        "worldclock",
        "prayer",
        "stopwatch",
        "countdown",
        "focus",
        "battery",
        "audio",
        "brightness",
        "quicksettings",
        "keyboard",
        "awake",
        "screenshot",
        "currency",
        "currency:EUR-GBP",
        "crypto",
        "crypto:ETH",
        "stockmarket",
        "stockmarket:NVDA",
        "dev_github_notifications",
        "dev_github_activity",
        "dev_github_overview",
        "githubactivity",
        "githubactivity:1",
        "gitstatus",
        "gitstatus:1",
        "dev_resend",
        "dev_linear",
        "dev_supabase",
        "dev_leetcode",
        "dev_plausible",
        "dev_datafast",
        "dev_dub",
        "twitch",
        "kick",
        "social_youtube",
        "social_twitch",
        "social_kick",
        "social_instagram",
        "social_x",
        "quicknotes",
        "stickynotes",
        "todo",
        "filedrop",
        "clipboardhistory",
        "email",
        "email:1",
        "custom:look-test",
    ];

    fn styled(runtime: &WidgetRuntime, id: &str, look: ChipLook) -> ChipLookData {
        let mut settings = DockSettings::default();
        settings.set_chip_look(id, look);
        match runtime.chip_spec(id, &settings, true) {
            WidgetChipSpec::Styled { data, .. } => data,
            other => panic!("{id} {look:?} must be styled: {other:?}"),
        }
    }

    #[test]
    fn looks_wrap_the_original_spec_and_leave_defaults_and_the_island_untouched() {
        let mut defaults = DockSettings::default();
        defaults.set_git_status_extra_repo_paths(vec![r"C:\repo".into()]);
        defaults.set_github_activity_extra_usernames(vec!["octo-cat".into()]);
        let runtime = WidgetRuntime::with_settings(&defaults);
        for id in WIDGETS {
            let original = runtime.chip_spec(id, &defaults, true);
            if ChipLookFamily::default_look_for_widget(id).is_original() {
                assert!(!matches!(original, WidgetChipSpec::Styled { .. }), "{id}");
            }
            let default_base = original.unstyled();
            for &look in ChipLookFamily::looks_for_widget(id)
                .iter()
                .filter(|l| !l.is_original())
            {
                let mut settings = defaults.clone();
                settings.set_chip_look(id, look);
                let chip = runtime.chip_spec(id, &settings, true);
                assert!(matches!(chip, WidgetChipSpec::Styled { .. }), "{id}");
                assert_eq!(
                    format!("{:?}", chip.unstyled()),
                    format!("{default_base:?}"),
                    "{id} {look:?}"
                );
                assert_eq!(chip.details_lines(), original.details_lines());
                assert_eq!(
                    format!("{:?}", runtime.island_chip_spec(id, &settings, true)),
                    format!("{:?}", runtime.island_chip_spec(id, &defaults, true)),
                    "{id} {look:?} must not restyle the Dynamic Island"
                );
                assert_eq!(
                    runtime.widget_width_dips_with_settings(id, &settings),
                    runtime.widget_width_dips_with_settings(id, &defaults),
                    "{id} {look:?} must not resize the Dynamic Island"
                );
            }
        }
    }

    #[test]
    fn changes_keep_their_direction_and_missing_ones_stay_missing() {
        let read = |text: Option<&str>, percent| quote_change(text.map(str::to_owned), percent);
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(
            read(Some("+0.38%"), Some(0.38)),
            (some("+0.38%"), QuoteMove::Up)
        );
        assert_eq!(
            read(Some("−0.24%"), Some(-0.24)),
            (some("−0.24%"), QuoteMove::Down)
        );
        assert_eq!(
            read(Some("+0.00%"), Some(0.0)),
            (some("0.00%"), QuoteMove::Flat)
        );
        assert_eq!(
            read(Some("−0.00%"), Some(-0.001)),
            (some("0.00%"), QuoteMove::Flat)
        );
        assert_eq!(read(None, None), (None, QuoteMove::Unknown));
        assert_eq!(read(Some("–"), Some(f64::NAN)), (None, QuoteMove::Unknown));
    }

    fn currency_snapshot(rate: f64, change: Option<f64>) -> telemetry::CurrencyQuoteSnapshot {
        let point = |value| telemetry::CurrencyRatePoint {
            date: "2026-01-02".into(),
            value,
        };
        telemetry::CurrencyQuoteSnapshot {
            base: "USD".into(),
            quote: "TRY".into(),
            published_on: "2026-01-02".into(),
            latest_reference_date: "2026-01-02".into(),
            retrieved_at_unix_ms: 1,
            rate,
            change_percent: change,
            history: vec![
                point(Some(1.0)),
                point(None),
                point(Some(3.0)),
                point(Some(2.0)),
            ],
            eur_to_quote: None,
            gbp_to_quote: None,
        }
    }

    #[test]
    fn quote_looks_read_the_cache_of_their_own_chip() {
        let mut settings = DockSettings::default();
        settings.set_currency_extra_pairs(&[("EUR".into(), "GBP".into())]);
        settings.set_chip_look("currency", ChipLook::Trend);
        let runtime = WidgetRuntime::with_settings(&settings);
        let read = |id: &str, settings: &DockSettings| match runtime.chip_spec(id, settings, true) {
            WidgetChipSpec::Styled {
                data:
                    ChipLookData::Quote {
                        symbol,
                        price,
                        change,
                        movement,
                        trend,
                        stale,
                        ..
                    },
                ..
            } => (symbol, price, change, movement, trend, stale),
            other => panic!("{other:?}"),
        };
        {
            let mut cache = runtime.currency.lock().expect("cache");
            cache.snapshot = Some(currency_snapshot(0.0312, Some(-0.5)));
            cache.status = telemetry::CurrencyStatus::Stale;
        }
        let (symbol, price, change, movement, trend, stale) = read("currency", &settings);
        assert_eq!(symbol, "USD/TRY");
        assert_eq!(price, Some(currency::format_rate(0.0312)));
        assert!(change.is_some_and(|change| change.starts_with('−')));
        assert_eq!(movement, QuoteMove::Down);
        assert_eq!(trend, [0, 1000, 500], "missing days are not readings");
        assert_eq!(
            format!(
                "{:?}",
                runtime.chip_spec("currency", &settings, true).unstyled()
            ),
            format!(
                "{:?}",
                runtime.chip_spec("currency", &DockSettings::default(), true)
            ),
            "the original chip inside a look shows the same quote"
        );
        assert!(stale);

        // The other pair has no data yet and borrows none.
        let (symbol, price, change, movement, trend, stale) = read("currency:EUR-GBP", &settings);
        assert_eq!(symbol, "EUR/GBP");
        assert_eq!((price, change), (None, None));
        assert_eq!(
            (movement, trend, stale),
            (QuoteMove::Unknown, Vec::new(), false)
        );

        // Other looks do not copy the history, and a hidden change stays hidden.
        settings.set_chip_look("currency", ChipLook::Badge);
        settings.set_currency_show_change(false);
        let (_, price, change, movement, trend, _) = read("currency", &settings);
        assert!(price.is_some() && change.is_none() && trend.is_empty());
        assert_eq!(movement, QuoteMove::Unknown);
    }

    fn level(base: WidgetChipSpec) -> (String, String, Option<u16>, MarkTone) {
        match control_look_data(&base) {
            Some(ChipLookData::Level {
                value,
                caption,
                share,
                tone,
                ..
            }) => (value, caption, share, tone),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn level_looks_report_the_state_and_leave_missing_readings_empty() {
        let battery = |present, percent, charging| {
            level(WidgetChipSpec::BatteryLiquid {
                present,
                percent,
                charging,
                wave_phase: 0.0,
            })
        };
        let read = |(_, _, share, tone)| (share, tone);
        assert_eq!(read(battery(true, 78, false)), (Some(780), MarkTone::Good));
        assert_eq!(read(battery(true, 14, true)), (Some(140), MarkTone::Accent));
        assert_eq!(read(battery(true, 25, false)), (Some(250), MarkTone::Alert));
        assert_eq!(read(battery(false, 0, false)), (None, MarkTone::Muted));

        let audio = |volume, muted| level(WidgetChipSpec::Audio { volume, muted });
        assert_eq!(read(audio(68, false)), (Some(680), MarkTone::Accent));
        assert_eq!(read(audio(68, true)), (Some(0), MarkTone::Alert));
        assert_eq!(audio(68, true).0, loc::t(loc::Key::WidgetDetailMuted));

        let brightness = |percent, monitor_count, linked, show_percent| {
            level(WidgetChipSpec::Brightness {
                percent,
                monitor_count,
                linked,
                show_percent,
            })
        };
        let (value, caption, share, _) = brightness(Some(75), 2, true, true);
        assert_eq!((value, share), (format_percent(75), Some(750)));
        assert!(caption.starts_with("2 · "), "{caption}");
        assert_eq!(brightness(Some(75), 2, true, false).0, "");
        let (value, caption, share, _) = brightness(None, 0, false, true);
        assert_eq!((value.as_str(), caption.as_str(), share), ("–", "", None));
    }

    #[test]
    fn awake_looks_follow_the_session() {
        let read = |mood, remaining: Option<&str>, keep_display| {
            let base = WidgetChipSpec::Awake {
                mood,
                label: "Awake",
                remaining: remaining.map(str::to_owned),
                keep_display,
            };
            match control_look_data(&base) {
                Some(ChipLookData::Awake {
                    active,
                    value,
                    detail,
                    tone,
                    ..
                }) => (active, value, detail, tone),
                other => panic!("{other:?}"),
            }
        };
        let text = |key: loc::Key| loc::t(key).to_owned();
        assert_eq!(
            read(CaffeineMood::Off, None, true),
            (
                false,
                "Awake".to_owned(),
                text(loc::Key::WidgetDetailOff),
                MarkTone::Muted
            )
        );
        assert_eq!(
            read(CaffeineMood::ActiveTimed, Some("1h 30m"), true),
            (
                true,
                "1h 30m".to_owned(),
                text(loc::Key::ChipLookDisplayOn),
                MarkTone::Warn
            )
        );
        assert_eq!(
            read(CaffeineMood::ActiveIndefinite, Some("∞"), false),
            (
                true,
                "∞".to_owned(),
                text(loc::Key::AwakeSystemOnly),
                MarkTone::Alert
            )
        );
    }

    #[test]
    fn a_timed_awake_session_names_its_end_and_others_have_none() {
        let mut settings = DockSettings::default();
        settings.set_chip_look("awake", ChipLook::Stripe);
        let runtime = WidgetRuntime::with_settings(&settings);
        assert!(matches!(
            styled(&runtime, "awake", ChipLook::Stripe),
            ChipLookData::Awake {
                active: false,
                until: None,
                share: None,
                ..
            }
        ));
        for (now, left, end) in [
            (0, 90 * 60, "01:30"),
            (22 * 3600 + 45 * 60, 90 * 60, "00:15"),
            // The last seconds of a minute do not show the minute before the end.
            (9 * 3600 + 59, 60 * 60, "10:01"),
        ] {
            assert_eq!(clock_after(now, left, true), end);
        }
        assert_ne!(clock_after(0, 0, false), clock_after(12 * 3600, 0, false));
    }

    #[test]
    fn stopwatch_looks_count_laps_and_turn_once_a_minute() {
        let mut runtime = WidgetRuntime::with_settings(&DockSettings::default());
        let read = |runtime: &WidgetRuntime| match styled(runtime, "stopwatch", ChipLook::Stripe) {
            ChipLookData::Timer {
                share,
                laps,
                total: None,
                sessions: None,
                ..
            } => (share, laps),
            other => panic!("{other:?}"),
        };
        assert_eq!(read(&runtime), (Some(0), String::new()));
        (runtime.stopwatch_secs, runtime.stopwatch_cs) = (75, 0);
        runtime.stopwatch_laps = vec![(40, 0), (70, 0)];
        let laps = loc::t(loc::Key::StopwatchLapCount.arg("2"));
        assert_eq!(read(&runtime), (Some(250), laps));
    }

    #[test]
    fn countdown_looks_use_the_running_total_and_never_invent_one() {
        let mut runtime = WidgetRuntime::with_settings(&DockSettings::default());
        let mut read = |running, remaining, total| {
            runtime.countdown_running = running;
            runtime.countdown_remaining_secs = remaining;
            runtime.countdown_total_secs = total;
            match styled(&runtime, "countdown", ChipLook::Ring) {
                ChipLookData::Timer {
                    state,
                    share,
                    total,
                    ..
                } => (state, share, total),
                other => panic!("{other:?}"),
            }
        };
        let full = Some("25:00".to_owned());
        for (running, remaining, state, share) in [
            (true, 750, TimerState::Running, 500),
            (true, 45, TimerState::Ending, 30),
            (false, 750, TimerState::Paused, 500),
            (false, 1500, TimerState::Ready, 1000),
            (false, 0, TimerState::Done, 0),
        ] {
            assert_eq!(
                read(running, remaining, 1500),
                (state, Some(share), full.clone())
            );
        }
        assert_eq!(read(false, 0, 0), (TimerState::Ready, None, None));
    }

    #[test]
    fn focus_looks_follow_the_phase_and_its_real_length() {
        use FocusPhase::{Break, Focus};
        let runtime = WidgetRuntime::with_settings(&DockSettings::default());
        let read = |phase, long, running, remaining| {
            runtime.focus.with_mut(|session| {
                session.phase = phase;
                session.is_long_break = long;
                session.running = running;
                session.remaining_secs = remaining;
                session.focus_minutes = 25;
                session.break_minutes = 5;
                session.long_break_minutes = 15;
                (session.sessions_target, session.sessions_completed) = (4, 5);
            });
            match styled(&runtime, "focus", ChipLook::Capsule) {
                ChipLookData::Timer {
                    kind,
                    state,
                    share,
                    sessions: Some((1, 4)),
                    ..
                } => (kind, state, share),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            read(Focus, false, false, 1500),
            (TimerKind::Focus, TimerState::Ready, Some(1000))
        );
        assert_eq!(
            read(Focus, false, true, 750),
            (TimerKind::Focus, TimerState::Running, Some(500))
        );
        assert_eq!(
            read(Break, false, false, 150),
            (TimerKind::Break, TimerState::Paused, Some(500))
        );
        assert_eq!(
            read(Break, true, true, 450),
            (TimerKind::Break, TimerState::Running, Some(500))
        );
    }

    #[test]
    fn each_location_reads_its_own_look() {
        let mut settings = DockSettings {
            worldclock_cities: vec!["tokyo".into(), "london".into()],
            ..DockSettings::default()
        };
        settings.set_chip_look("worldclock@london", ChipLook::UtcBadge);
        let runtime = WidgetRuntime::with_settings(&settings);
        assert!(matches!(
            runtime.chip_spec("worldclock", &settings, true),
            WidgetChipSpec::WorldClock { .. }
        ));
        let WidgetChipSpec::Styled { look, data, .. } =
            runtime.chip_spec("worldclock@london", &settings, true)
        else {
            panic!("london must be styled");
        };
        assert_eq!(look, ChipLook::UtcBadge);
        assert!(matches!(
            data,
            ChipLookData::City { code, minute: Some(0..1440), .. } if code == "LON"
        ));
    }
}
