//! Calendar & Next Meeting widget polling, chip formatting, flyout builder, and Dynamic Island view.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use opentaskbar_core::{civil_from_days, days_from_civil};

use super::{
    DockSettings, FlyoutBlock, FlyoutSpec, IslandDetailAction, IslandDetailSpec, WidgetChipSpec,
    design, flyout, loc, pins,
    telemetry::{
        self, CALENDAR_ICS_URL_SECRET_KEY, CalendarError, CalendarEvent, CalendarMood,
        CalendarView, MeetingLink,
    },
    widget_name,
};
use opentaskbar_ui::flyout::FlyoutButton;

const POLL_INTERVAL: Duration = Duration::from_mins(5);
const MAX_CACHE_AGE: Duration = Duration::from_mins(30);
const SECONDS_PER_DAY: i64 = 86_400;

pub const ACTION_JOIN_PRIMARY: u32 = 1;
pub const ACTION_REFRESH: u32 = 2;
pub const ACTION_OPEN_SETTINGS: u32 = 3;
pub const ACTION_TIMELINE_BASE: u32 = 100;

#[derive(Default)]
struct CalendarFeed {
    enabled: bool,
    local_path: String,
    credential_stamp: Option<SystemTime>,
    generation: u64,
    busy: bool,
    next_poll: Option<Instant>,
    cooldown: Option<Instant>,
    etag: Option<String>,
    events: Option<(Instant, Arc<Vec<CalendarEvent>>)>,
    error: Option<CalendarError>,
    live_update: Option<flyout::LiveUpdateHandle>,
}

static FEED: LazyLock<Mutex<CalendarFeed>> = LazyLock::new(Mutex::default);

fn credential_stamp() -> Option<SystemTime> {
    telemetry::secret_file_path(CALENDAR_ICS_URL_SECRET_KEY)
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok())
}

/// Returns whether either a DPAPI-stored HTTPS `.ics` URL or a local `.ics` file path is configured.
pub fn is_configured(settings: &DockSettings) -> bool {
    telemetry::has_dpapi_secret(CALENDAR_ICS_URL_SECRET_KEY)
        || !settings.calendar_ics_path.trim().is_empty()
}

/// Registers or clears the active flyout's live-update handle so manual refreshes repaint immediately.
pub fn set_live_update_handle(handle: Option<flyout::LiveUpdateHandle>) {
    if let Ok(mut feed) = FEED.lock() {
        feed.live_update = handle;
    }
}

/// Called from the dock tick and on settings reload. Only a reload or config change probes the
/// DPAPI secret file timestamp, so idle ticks perform zero disk I/O.
pub fn poll(settings: &DockSettings, reloaded: bool) {
    poll_inner(settings, reloaded, false);
}

/// Triggers an immediate background refresh (e.g. from the flyout Refresh button).
pub fn force_refresh(settings: &DockSettings) {
    poll_inner(settings, true, true);
}

fn poll_inner(settings: &DockSettings, reloaded: bool, force: bool) {
    let Ok(mut feed) = FEED.lock() else { return };
    let now = Instant::now();
    let enabled = settings.is_widget_enabled("calendar") || settings.is_widget_enabled("clock");
    let local_path = settings.calendar_ics_path.trim();

    if !enabled && !feed.enabled && !force {
        return;
    }

    let enabled_changed = feed.enabled != enabled;
    let path_changed = feed.local_path != local_path;
    // The cached stamp is the URL half of is_configured. Checking the secret
    // store on every tick would reintroduce periodic disk access for clock-only users.
    let stamp = if reloaded || enabled_changed || path_changed || force {
        credential_stamp()
    } else {
        feed.credential_stamp
    };
    let cred_changed = stamp != feed.credential_stamp;

    if enabled_changed || path_changed || cred_changed {
        feed.enabled = enabled;
        local_path.clone_into(&mut feed.local_path);
        feed.credential_stamp = stamp;
        feed.generation = feed.generation.wrapping_add(1);
        feed.next_poll = None;
        if path_changed || cred_changed {
            feed.etag = None;
            feed.events = None;
            feed.error = None;
            feed.cooldown = None;
        }
    }

    if feed.credential_stamp.is_none() && feed.local_path.is_empty() {
        feed.error = Some(CalendarError::Unconfigured);
        return;
    }
    if !feed.enabled
        || feed.busy
        || (!force && feed.next_poll.is_some_and(|next| now < next))
        || feed.cooldown.is_some_and(|until| now < until)
    {
        return;
    }

    feed.busy = true;
    let generation = feed.generation;
    let path_owned = feed.local_path.clone();
    let etag_owned = if force { None } else { feed.etag.clone() };
    if std::thread::Builder::new()
        .name("calendar-ics".to_owned())
        .spawn(move || refresh_worker(generation, &path_owned, etag_owned.as_deref()))
        .is_err()
    {
        feed.busy = false;
        feed.next_poll = Some(now + POLL_INTERVAL);
        feed.error = Some(CalendarError::Unavailable);
    }
}

struct BusyResetGuard;

impl Drop for BusyResetGuard {
    fn drop(&mut self) {
        if let Ok(mut feed) = FEED.lock() {
            feed.busy = false;
        }
    }
}

fn refresh_worker(generation: u64, local_path: &str, etag: Option<&str>) {
    let _busy_guard = BusyResetGuard;
    let now_unix = telemetry::now_unix_secs();
    let result = telemetry::fetch_calendar_source(local_path, etag, now_unix);
    let handle_to_notify = {
        let Ok(mut feed) = FEED.lock() else { return };
        let now = Instant::now();
        feed.busy = false;
        if let Err(CalendarError::RateLimited(delay)) = result {
            feed.cooldown = feed.cooldown.max(Some(now + delay));
        }
        if feed.generation != generation {
            return;
        }
        feed.next_poll = Some(now + POLL_INTERVAL);
        match result {
            Ok(fetched) => {
                if fetched.etag.is_some() {
                    feed.etag = fetched.etag;
                }
                if fetched.not_modified {
                    if let Some((_, existing)) = feed.events.as_ref() {
                        feed.events = Some((now, Arc::clone(existing)));
                    }
                } else {
                    feed.events = Some((now, Arc::new(fetched.events)));
                }
                feed.error = None;
            }
            Err(error) => {
                if matches!(
                    error,
                    CalendarError::Unconfigured
                        | CalendarError::InvalidSource
                        | CalendarError::Unauthorized
                        | CalendarError::NotFound
                        | CalendarError::FileNotFound
                        | CalendarError::FileTooLarge
                ) {
                    feed.events = None;
                }
                feed.error = Some(error);
            }
        }
        feed.live_update.clone()
    };
    if let Some(handle) = handle_to_notify {
        handle.notify();
    }
}

fn snapshot(settings: &DockSettings) -> (Option<Arc<Vec<CalendarEvent>>>, Option<CalendarError>) {
    let Ok(feed) = FEED.lock() else {
        return (None, Some(CalendarError::Unavailable));
    };
    let local_path = settings.calendar_ics_path.trim();
    if feed.credential_stamp.is_none() && local_path.is_empty() {
        return (None, Some(CalendarError::Unconfigured));
    }
    let events = feed
        .events
        .as_ref()
        .filter(|(at, _)| at.elapsed() < MAX_CACHE_AGE && feed.local_path == local_path)
        .map(|(_, ev)| Arc::clone(ev));
    let error = feed.error.or_else(|| {
        feed.cooldown
            .filter(|until| *until > Instant::now())
            .map(|until| {
                CalendarError::RateLimited(until.saturating_duration_since(Instant::now()))
            })
    });
    (events, error)
}

type Date = (i32, u32, u32);

pub(crate) fn day_number((year, month, day): Date) -> i64 {
    days_from_civil(year.into(), month.into(), day.into())
}

fn local_span(ev: &CalendarEvent, offset: i64) -> (i64, i64) {
    // DTEND is exclusive. An instant without a duration still marks its start day.
    let last = (ev.end_unix - 1).max(ev.start_unix);
    (
        (ev.start_unix + offset).div_euclid(SECONDS_PER_DAY),
        (last + offset).div_euclid(SECONDS_PER_DAY),
    )
}

fn overlapping(events: &[CalendarEvent], offset: i64, start: i64, end: i64) -> Vec<CalendarEvent> {
    events
        .iter()
        .filter(|ev| {
            let (first, last) = local_span(ev, offset);
            first <= end && last >= start
        })
        .cloned()
        .collect()
}

/// Cached occurrences overlapping the requested local month.
pub fn events_for_month(settings: &DockSettings, year: i32, month: u32) -> Vec<CalendarEvent> {
    if !(1..=12).contains(&month) {
        return Vec::new();
    }
    let Some(events) = snapshot(settings).0 else {
        return Vec::new();
    };
    let start = day_number((year, month, 1));
    overlapping(
        &events,
        telemetry::local_utc_offset_secs(),
        start,
        start + i64::from(telemetry::days_in_month(year, month)) - 1,
    )
}

/// Cached occurrences overlapping a local date, in feed order.
pub fn events_for_date(settings: &DockSettings, date: Date) -> Vec<CalendarEvent> {
    let Some(events) = snapshot(settings).0 else {
        return Vec::new();
    };
    let day = day_number(date);
    overlapping(&events, telemetry::local_utc_offset_secs(), day, day)
}

fn marked_days(events: &[CalendarEvent], offset: i64, start: i64, end: i64) -> HashSet<Date> {
    let mut days = HashSet::new();
    for ev in events {
        let (first, last) = local_span(ev, offset);
        for day in first.max(start)..=last.min(end) {
            let (y, m, d) = civil_from_days(day);
            days.insert((y as i32, m as u32, d as u32));
        }
    }
    days
}

/// Local dates with cached events, clipped to the inclusive Unix day range.
pub fn event_days_in_range(settings: &DockSettings, start_day: i64, end_day: i64) -> HashSet<Date> {
    let Some(events) = snapshot(settings).0 else {
        return HashSet::new();
    };
    marked_days(
        &events,
        telemetry::local_utc_offset_secs(),
        start_day,
        end_day,
    )
}

/// Evaluates the live calendar view from the current cache, or `None` if unavailable/unconfigured.
pub fn current_view(settings: &DockSettings) -> Option<CalendarView> {
    let (events, _) = snapshot(settings);
    let events = events?;
    Some(telemetry::evaluate_calendar_view(
        &events,
        telemetry::now_unix_secs(),
        telemetry::local_utc_offset_secs(),
        settings.calendar_show_all_day,
    ))
}

/// Returns the active [`CalendarMood`] when live calendar data is available.
pub fn current_mood(settings: &DockSettings) -> Option<CalendarMood> {
    current_view(settings).map(|v| v.mood)
}

/// Strictly validates an `https://` meeting URL and opens it via the Windows shell.
pub fn launch_meeting_url(url: &str) -> bool {
    if !telemetry::is_safe_https_url(url) {
        return false;
    }
    pins::launch(url.to_owned());
    true
}

/// Launches the current or next meeting's validated `https://` link (used by Dynamic Island).
pub fn launch_primary_meeting(settings: &DockSettings) -> bool {
    let Some(view) = current_view(settings) else {
        return false;
    };
    let hero = view.current.as_ref().or(view.next.as_ref());
    hero.and_then(|ev| ev.meeting.as_ref())
        .is_some_and(|link| launch_meeting_url(&link.url))
}

pub(crate) fn event_title(ev: &CalendarEvent) -> String {
    let trimmed = ev.summary.trim();
    if trimmed.is_empty() {
        loc::t("CalendarUntitled")
    } else {
        trimmed.to_owned()
    }
}

fn short_title(title: &str, max_chars: usize) -> String {
    let trimmed = title.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    let end = out.trim_end().len();
    out.truncate(end);
    out.push('…');
    out
}

fn format_duration_short(minutes: i64) -> String {
    let mins = minutes.max(1);
    if mins < 60 {
        loc::t_fmt("CalendarMinutesShort", &[&mins.to_string()])
    } else {
        let h = mins / 60;
        let m = mins % 60;
        if m == 0 {
            loc::t_fmt("WidgetDurationHour", &[&h.to_string()])
        } else {
            loc::t_fmt(
                "CalendarHoursMinutesShort",
                &[&h.to_string(), &m.to_string()],
            )
        }
    }
}

pub(crate) fn format_clock_hm(unix: i64, local_offset_secs: i64, clock_24h: bool) -> String {
    let local_secs = (unix + local_offset_secs).rem_euclid(SECONDS_PER_DAY);
    let hour = (local_secs / 3600) as u32;
    let minute = ((local_secs % 3600) / 60) as u32;
    if clock_24h {
        format!("{hour:02}:{minute:02}")
    } else {
        let suffix = if hour < 12 {
            loc::t("ClockAm")
        } else {
            loc::t("ClockPm")
        };
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{h12}:{minute:02} {suffix}")
    }
}

fn format_time_range(ev: &CalendarEvent, local_offset_secs: i64, clock_24h: bool) -> String {
    if ev.all_day {
        return loc::t("CalendarAllDay");
    }
    let start = format_clock_hm(ev.start_unix, local_offset_secs, clock_24h);
    if ev.end_unix > ev.start_unix {
        let end = format_clock_hm(ev.end_unix, local_offset_secs, clock_24h);
        format!("{start} – {end}")
    } else {
        start
    }
}

fn format_timeline_pill(
    ev: &CalendarEvent,
    now_unix: i64,
    local_offset_secs: i64,
    clock_24h: bool,
) -> String {
    let today_day = (now_unix + local_offset_secs).div_euclid(SECONDS_PER_DAY);
    let ev_day = (ev.start_unix + local_offset_secs).div_euclid(SECONDS_PER_DAY);
    let time_part = if ev.all_day {
        loc::t("CalendarAllDay")
    } else {
        format_clock_hm(ev.start_unix, local_offset_secs, clock_24h)
    };
    if ev_day <= today_day {
        time_part
    } else if ev_day == today_day + 1 {
        format!("{} · {time_part}", loc::t("WeatherTomorrow"))
    } else {
        let (_, m, d) = civil_from_days(ev_day);
        format!("{m:02}/{d:02} · {time_part}")
    }
}

fn status_text(error: Option<CalendarError>, cached: bool) -> String {
    let label = loc::t(match error {
        None => "AiUsageStatusLoading",
        Some(CalendarError::Unconfigured) => "CalendarConfigure",
        Some(CalendarError::InvalidSource) => "CalendarInvalidSource",
        Some(CalendarError::Unauthorized) => "DeveloperAccessDenied",
        Some(CalendarError::NotFound | CalendarError::FileNotFound) => "CalendarNotFound",
        Some(CalendarError::FileTooLarge) => "CalendarFileTooLarge",
        Some(CalendarError::RateLimited(_)) => "DeveloperRateLimited",
        Some(CalendarError::ParseError) => "CalendarParseError",
        Some(CalendarError::Unavailable) => "SystemDataUnavailable",
    });
    if cached && error.is_some() {
        format!("{} · {label}", loc::t("DeveloperCached"))
    } else {
        label
    }
}

fn join_button_label(link: &MeetingLink) -> String {
    loc::t_fmt("CalendarJoinProvider", &[link.provider.name()])
}

/// Builds a Calendar chip from a given [`CalendarView`] (pure helper for unit tests and live rendering).
pub fn chip_from_view(
    view: &CalendarView,
    local_offset_secs: i64,
    clock_24h: bool,
) -> WidgetChipSpec {
    match view.mood {
        CalendarMood::InMeeting => {
            let mins = view.minutes_remaining.unwrap_or(1);
            let primary = format!(
                "{} · {}",
                loc::t("CalendarInCall"),
                format_duration_short(mins)
            );
            let secondary = view
                .current
                .as_ref()
                .map(|ev| short_title(&event_title(ev), 18))
                .unwrap_or_default();
            let has_meeting_link = view.current.as_ref().is_some_and(|ev| ev.meeting.is_some());
            WidgetChipSpec::Calendar {
                available: true,
                mood: CalendarMood::InMeeting,
                primary,
                secondary,
                has_meeting_link,
            }
        }
        CalendarMood::UpcomingSoon => {
            let mins = view.minutes_until_next.unwrap_or(1);
            let title = view.next.as_ref().map_or_else(
                || loc::t("WidgetCalendar"),
                |ev| short_title(&event_title(ev), 11),
            );
            let primary = format!("{title} · {}", format_duration_short(mins));
            let secondary = view
                .next
                .as_ref()
                .map(|ev| {
                    let t = format_clock_hm(ev.start_unix, local_offset_secs, clock_24h);
                    if let Some(ref link) = ev.meeting {
                        format!("{t} · {}", link.provider.name())
                    } else {
                        t
                    }
                })
                .unwrap_or_default();
            let has_meeting_link = view.next.as_ref().is_some_and(|ev| ev.meeting.is_some());
            WidgetChipSpec::Calendar {
                available: true,
                mood: CalendarMood::UpcomingSoon,
                primary,
                secondary,
                has_meeting_link,
            }
        }
        CalendarMood::UpcomingLater => {
            let (primary, secondary, has_link) = if let Some(ref ev) = view.next {
                let start_t = format_clock_hm(ev.start_unix, local_offset_secs, clock_24h);
                let title = short_title(&event_title(ev), 11);
                let mins = view.minutes_until_next.unwrap_or(15);
                (
                    format!("{start_t} {title}"),
                    loc::t_fmt("CalendarInDuration", &[&format_duration_short(mins)]),
                    ev.meeting.is_some(),
                )
            } else {
                (loc::t("CalendarFree"), loc::t("CalendarNoMoreToday"), false)
            };
            WidgetChipSpec::Calendar {
                available: true,
                mood: CalendarMood::UpcomingLater,
                primary,
                secondary,
                has_meeting_link: has_link,
            }
        }
        CalendarMood::Free => {
            let secondary = if let Some(ref ev) = view.next {
                let start_t = format_clock_hm(ev.start_unix, local_offset_secs, clock_24h);
                format!("{} · {start_t}", loc::t("WeatherTomorrow"))
            } else {
                loc::t("CalendarNoMoreToday")
            };
            WidgetChipSpec::Calendar {
                available: true,
                mood: CalendarMood::Free,
                primary: loc::t("CalendarFree"),
                secondary,
                has_meeting_link: false,
            }
        }
    }
}

pub(super) fn chip(settings: &DockSettings) -> WidgetChipSpec {
    let (events, error) = snapshot(settings);
    if let Some(events) = events {
        let local_offset = telemetry::local_utc_offset_secs();
        let view = telemetry::evaluate_calendar_view(
            &events,
            telemetry::now_unix_secs(),
            local_offset,
            settings.calendar_show_all_day,
        );
        return chip_from_view(&view, local_offset, settings.clock_24_hour);
    }
    WidgetChipSpec::Calendar {
        available: false,
        mood: CalendarMood::Free,
        primary: widget_name("calendar"),
        secondary: status_text(error, false),
        has_meeting_link: false,
    }
}

pub(super) fn tooltip(settings: &DockSettings) -> String {
    let (events, error) = snapshot(settings);
    let mut lines = vec![widget_name("calendar")];
    if let Some(events) = events {
        let local_offset = telemetry::local_utc_offset_secs();
        let view = telemetry::evaluate_calendar_view(
            &events,
            telemetry::now_unix_secs(),
            local_offset,
            settings.calendar_show_all_day,
        );
        if let Some(ref cur) = view.current {
            let mins = view.minutes_remaining.unwrap_or(1);
            lines.push(format!(
                "{} · {}",
                event_title(cur),
                loc::t_fmt("CalendarNowRemaining", &[&format_duration_short(mins)])
            ));
        } else if let Some(ref next) = view.next {
            let range = format_time_range(next, local_offset, settings.clock_24_hour);
            lines.push(format!("{} · {range}", event_title(next)));
        } else {
            lines.push(loc::t("CalendarFreeToday"));
        }
    }
    if error.is_some() {
        lines.push(status_text(error, false));
    }
    lines.join("\n")
}

/// Builds the Calendar flyout along with its primary join URL (if any) and per-timeline-row URLs.
pub fn flyout_with_links(
    settings: &DockSettings,
    is_dark: bool,
) -> (FlyoutSpec, Option<String>, Vec<Option<String>>) {
    let (events, error) = snapshot(settings);
    let local_offset = telemetry::local_utc_offset_secs();
    let now_unix = telemetry::now_unix_secs();
    let view = events.as_deref().map(|evs| {
        telemetry::evaluate_calendar_view(
            evs,
            now_unix,
            local_offset,
            settings.calendar_show_all_day,
        )
    });
    build_flyout_from_view(
        view.as_ref(),
        error,
        is_configured(settings),
        now_unix,
        local_offset,
        settings.clock_24_hour,
        is_dark,
    )
}

/// Pure flyout builder used by both live runtime and unit tests.
#[allow(clippy::too_many_arguments)]
pub fn build_flyout_from_view(
    view: Option<&CalendarView>,
    error: Option<CalendarError>,
    configured: bool,
    now_unix: i64,
    local_offset_secs: i64,
    clock_24h: bool,
    is_dark: bool,
) -> (FlyoutSpec, Option<String>, Vec<Option<String>>) {
    let mut blocks = Vec::new();
    let mut primary_url: Option<String> = None;
    let mut row_urls: Vec<Option<String>> = Vec::new();
    let atmosphere = view.map(|v| opentaskbar_ui::atmosphere::SurfaceAtmosphere::Calendar(v.mood));
    let pal = opentaskbar_design::active_palette(is_dark);
    let accent_color = atmosphere.map_or(pal.widget_accent, |scene| scene.palette(is_dark).accent);

    if let Some(view) = view {
        let hero_event = view.current.as_ref().or(view.next.as_ref());
        let (hero_title, hero_subtitle, hero_badge, hero_glyph) =
            if let Some(cur) = view.current.as_ref() {
                let range = format_time_range(cur, local_offset_secs, clock_24h);
                let sub = if let Some(ref link) = cur.meeting {
                    format!("{range} · {}", link.provider.name())
                } else {
                    range
                };
                let mins = view.minutes_remaining.unwrap_or(1);
                (
                    event_title(cur),
                    Some(sub),
                    Some(loc::t_fmt(
                        "CalendarNowRemaining",
                        &[&format_duration_short(mins)],
                    )),
                    if cur.meeting.is_some() {
                        0xe714
                    } else {
                        0xe787
                    },
                )
            } else if let Some(next) = view.next.as_ref()
                && view.mood != CalendarMood::Free
            {
                let range = format_time_range(next, local_offset_secs, clock_24h);
                let sub = if let Some(ref link) = next.meeting {
                    format!("{range} · {}", link.provider.name())
                } else {
                    range
                };
                let mins = view.minutes_until_next.unwrap_or(1);
                (
                    event_title(next),
                    Some(sub),
                    Some(loc::t_fmt(
                        "CalendarInDuration",
                        &[&format_duration_short(mins)],
                    )),
                    if next.meeting.is_some() {
                        0xe714
                    } else {
                        0xe787
                    },
                )
            } else {
                let sub = view.next.as_ref().map(|ev| {
                    format!(
                        "{} · {} · {}",
                        loc::t("WeatherTomorrow"),
                        format_clock_hm(ev.start_unix, local_offset_secs, clock_24h),
                        short_title(&event_title(ev), 24)
                    )
                });
                (
                    loc::t("CalendarFreeToday"),
                    sub.or_else(|| Some(loc::t("CalendarNoMoreToday"))),
                    Some(loc::t("CalendarFree")),
                    0xe787,
                )
            };

        blocks.push(FlyoutBlock::HeroHeader {
            glyph: hero_glyph,
            glyph_color: accent_color,
            title: hero_title,
            subtitle: hero_subtitle,
            right_value: hero_badge,
        });

        if let Some(ev) = hero_event
            && let Some(ref link) = ev.meeting
            && telemetry::is_safe_https_url(&link.url)
        {
            primary_url = Some(link.url.clone());
            blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                ACTION_JOIN_PRIMARY,
                join_button_label(link),
                true,
            )]));
        }

        if !view.upcoming.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("CalendarUpcomingHeading"),
                value: String::new(),
            });
            for (idx, ev) in view.upcoming.iter().enumerate() {
                let pill = format_timeline_pill(ev, now_unix, local_offset_secs, clock_24h);
                let title = event_title(ev);
                if let Some(ref link) = ev.meeting
                    && telemetry::is_safe_https_url(&link.url)
                {
                    row_urls.push(Some(link.url.clone()));
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: ACTION_TIMELINE_BASE + idx as u32,
                        glyph: 0xe714,
                        glyph_color: accent_color,
                        title,
                        subtitle: Some(format!("{pill} · {}", link.provider.name())),
                        badge: Some(loc::t("CalendarJoinShort")),
                    });
                } else {
                    row_urls.push(None);
                    blocks.push(FlyoutBlock::GlyphStatRow {
                        glyph: 0xe787,
                        glyph_color: accent_color,
                        icon: None,
                        label: title,
                        detail: ev.location.clone(),
                        value: pill,
                    });
                }
            }
        }
    }

    if !configured {
        blocks.push(FlyoutBlock::Note(loc::t("CalendarSetupGuide")));
        blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
            ACTION_OPEN_SETTINGS,
            loc::t("CalendarConfigureButton"),
            true,
        )]));
    } else {
        if view.is_none() || error.is_some() {
            blocks.push(FlyoutBlock::Note(status_text(error, view.is_some())));
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(ACTION_REFRESH, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
            FlyoutButton::new(ACTION_OPEN_SETTINGS, loc::t("Settings"), false).with_glyph(0xE713),
        ]));
    }

    let spec = FlyoutSpec {
        atmosphere,
        title: if view.is_some() {
            String::new()
        } else {
            widget_name("calendar")
        },
        subtitle: None,
        width_dips: 340.0,
        blocks,
    };
    (spec, primary_url, row_urls)
}

pub(super) fn island(settings: &DockSettings) -> IslandDetailSpec {
    let (events, error) = snapshot(settings);
    let local_offset = telemetry::local_utc_offset_secs();
    let now_unix = telemetry::now_unix_secs();
    if let Some(events) = events {
        let view = telemetry::evaluate_calendar_view(
            &events,
            now_unix,
            local_offset,
            settings.calendar_show_all_day,
        );
        let hero = view.current.as_ref().or(view.next.as_ref());
        let (headline, subtitle) = if let Some(cur) = view.current.as_ref() {
            let mins = view.minutes_remaining.unwrap_or(1);
            (
                event_title(cur),
                loc::t_fmt("CalendarNowRemaining", &[&format_duration_short(mins)]),
            )
        } else if let Some(next) = view.next.as_ref()
            && view.mood != CalendarMood::Free
        {
            let mins = view.minutes_until_next.unwrap_or(1);
            (
                event_title(next),
                format!(
                    "{} · {}",
                    format_clock_hm(next.start_unix, local_offset, settings.clock_24_hour),
                    loc::t_fmt("CalendarInDuration", &[&format_duration_short(mins)])
                ),
            )
        } else {
            (loc::t("CalendarFreeToday"), loc::t("CalendarNoMoreToday"))
        };
        let rows = view
            .upcoming
            .iter()
            .take(4)
            .map(|ev| {
                super::WidgetRuntime::island_detail_row(
                    event_title(ev),
                    format_timeline_pill(ev, now_unix, local_offset, settings.clock_24_hour),
                    None,
                )
            })
            .collect();
        let mut actions = Vec::new();
        if let Some(ev) = hero
            && let Some(ref link) = ev.meeting
            && telemetry::is_safe_https_url(&link.url)
        {
            actions.push(IslandDetailAction {
                id: "join".to_owned(),
                label: join_button_label(link),
                primary: true,
            });
        }
        actions.push(IslandDetailAction {
            id: "refresh".to_owned(),
            label: loc::t("AiUsageRefresh"),
            primary: actions.is_empty(),
        });
        return IslandDetailSpec {
            widget_id: "calendar".to_owned(),
            title: widget_name("calendar"),
            headline,
            subtitle,
            rows,
            actions,
            has_full_flyout: true,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        };
    }

    // One message, stated once; the empty card draws its own name above it.
    let configured = is_configured(settings);
    IslandDetailSpec {
        widget_id: "calendar".to_owned(),
        title: widget_name("calendar"),
        headline: status_text(error, false),
        subtitle: String::new(),
        rows: Vec::new(),
        actions: vec![IslandDetailAction {
            id: if configured {
                "refresh"
            } else {
                "open_settings"
            }
            .to_owned(),
            label: loc::t(if configured {
                "AiUsageRefresh"
            } else {
                "CalendarConfigureButton"
            }),
            primary: true,
        }],
        has_full_flyout: true,
        stats: None,
        live: None,
        productivity: None,
        dev: None,
        empty: Some(super::IslandEmptyState {
            glyph: "\u{E787}",
            message: status_text(error, false),
            caption: String::new(),
            meta: String::new(),
        }),
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn events_for_date_and_event_days_in_range_respect_local_midnight() {
        let day = day_number((2026, 12, 31));
        let offset = 3600;
        let midnight = day * SECONDS_PER_DAY - offset;
        let events = [CalendarEvent {
            uid: String::new(),
            summary: String::new(),
            start_unix: midnight - 60,
            end_unix: midnight + SECONDS_PER_DAY,
            all_day: false,
            location: None,
            meeting: None,
        }];
        assert_eq!(overlapping(&events, offset, day, day), events);
        assert_eq!(
            overlapping(&events, offset, day + 1, day + 1),
            Vec::<CalendarEvent>::new()
        );
        assert_eq!(
            marked_days(&events, offset, day - 1, day + 1),
            HashSet::from([(2026, 12, 30), (2026, 12, 31)])
        );
        assert_eq!(
            marked_days(&events, offset, day, day),
            HashSet::from([(2026, 12, 31)])
        );
    }
}
