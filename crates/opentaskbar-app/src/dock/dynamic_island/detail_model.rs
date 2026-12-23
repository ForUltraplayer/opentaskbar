//! Window-independent core of the expanded Dynamic Island detail card.
//!
//! Collects card content through [`build_detail_model`] and sizes it with
//! [`expanded_detail_height`] so layout, rendering, and hit testing share one
//! snapshot. Only window-local interaction state (hover, press, scroll,
//! selected clock day, note draft) is passed in by the caller.

use std::fmt::Write as _;

use crate::dock::dcomp::{
    IslandClockDetail, IslandClockNoteEntry, IslandDetailRender, IslandMediaDetail,
    IslandPack7Detail, IslandPrayerDetail, IslandWeatherDetail, IslandWeatherForecastRow,
};
use crate::dock::dynamic_island::*;
use opentaskbar_core::settings::SurfaceBackground;

/// Interaction state of the Clock card's calendar and day-notes drawer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClockDetailInputs<'a> {
    pub(crate) selected_day: Option<(i32, u32, u32)>,
    pub(crate) note_draft: &'a str,
    pub(crate) note_input_focused: bool,
    pub(crate) hovered_day: Option<u32>,
    pub(crate) focused_day: Option<u32>,
    pub(crate) hovered_drawer_target: Option<ClockDrawerTarget>,
}

/// Window geometry and interaction state the detail card is built for.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent window flags, not a state machine
pub(crate) struct DetailInputs<'a> {
    pub(crate) settings: &'a DockSettings,
    pub(crate) is_dark: bool,
    pub(crate) width_dips: f32,
    pub(crate) height_dips: f32,
    /// Progress of the expanded-to-maximized transition, including the reverse transition.
    pub(crate) maximized_progress: f32,
    pub(crate) header_height_dips: f32,
    pub(crate) bottom_inset: f32,
    pub(crate) scroll_offset: f32,
    /// The Notch System Stats body replaces the generic card (Notch style only).
    pub(crate) notch_stats: bool,
    /// Whether the trailing "open the full flyout" button may be shown at all.
    pub(crate) allow_open_full: bool,
    pub(crate) copied_clip: Option<u64>,
    pub(crate) media_scrub_ratio: Option<f32>,
    pub(crate) hovered_media_bar: bool,
    pub(crate) clock: ClockDetailInputs<'a>,
}

/// Everything one expanded detail card draws, owned so a window can keep it.
pub(crate) struct DetailModel {
    pub(crate) spec: IslandDetailSpec,
    pub(crate) quotes: Option<Vec<widgets::island_quotes::QuoteRow>>,
    pub(crate) media: Option<IslandMediaDetail>,
    pub(crate) prayer: Option<IslandPrayerDetail>,
    pub(crate) clock: Option<IslandClockDetail>,
    pub(crate) weather: Option<IslandWeatherDetail>,
    pub(crate) pack7: Option<IslandPack7Detail>,
    /// The spec's stats body is drawn (Notch System Stats).
    pub(crate) show_stats: bool,
    pub(crate) open_full: bool,
    pub(crate) is_prayer: bool,
    pub(crate) layout: IslandDetailLayout,
    /// Window height of a card measured from its content (empty states, compact quotes);
    /// `None` for the cards sized by widget id.
    pub(crate) measured_height: Option<f32>,
    /// Calendar note ids in drawer order, for the delete buttons.
    pub(crate) clock_note_ids: Vec<u64>,
}

/// Expanded card height of a non-system widget (System & Controls cards size
/// themselves from their `SystemCard`).
pub(crate) fn expanded_detail_height(
    widget_id: Option<&str>,
    width_dips: f32,
    bottom_inset: f32,
    clock_drawer_open: bool,
) -> f32 {
    match widget_id.map(registry::canonical_widget_id) {
        Some("media") => MEDIA_EXPANDED_HEIGHT_DIPS,
        Some("clock") => {
            if clock_drawer_open {
                CLOCK_EXPANDED_HEIGHT_DIPS + CLOCK_NOTES_DRAWER_HEIGHT_DIPS
            } else {
                CLOCK_EXPANDED_HEIGHT_DIPS
            }
        }
        Some("prayer") => CLOCK_EXPANDED_HEIGHT_DIPS,
        Some("weather") => WEATHER_EXPANDED_HEIGHT_DIPS,
        Some(id) if widgets::island_quotes::is_quote_page(id) => 344.0,
        Some(id) if is_dev_analytics_widget(id) => DEV_EXPANDED_HEIGHT_DIPS,
        Some("twitch" | "kick" | "social_youtube") => {
            island_live_expanded_height(width_dips, bottom_inset)
        }
        Some("awake") => card_kit::fit_bottom_inset(
            widgets::island_productivity::expanded_height("awake")
                .unwrap_or_else(|| policy::island_height_dips(true)),
            bottom_inset,
        ),
        Some(id) => widgets::island_productivity::expanded_height(id)
            .unwrap_or_else(|| policy::island_height_dips(true)),
        None => policy::island_height_dips(true),
    }
}

fn media_detail(runtime: &mut WidgetRuntime, inputs: &DetailInputs<'_>) -> IslandMediaDetail {
    let snap = runtime.media_snapshot();
    let has_media = !snap.title.is_empty();
    let pos_f64 = snap.effective_position_secs_f64().max(0.0);
    let dur_f64 = snap.effective_duration_secs_f64().max(0.0);
    let pos_secs = pos_f64.floor() as u64;
    let dur_secs = dur_f64.round() as u64;
    let (position_text, duration_text, progress) = if has_media && dur_f64 > 0.0 {
        if let Some(scrub) = inputs.media_scrub_ratio {
            let scrub = scrub.clamp(0.0, 1.0);
            let scrub_secs = (f64::from(scrub) * dur_f64).round() as u64;
            (
                format!("{}:{:02}", scrub_secs / 60, scrub_secs % 60),
                format!("{}:{:02}", dur_secs / 60, dur_secs % 60),
                Some(scrub),
            )
        } else {
            (
                format!("{}:{:02}", pos_secs / 60, pos_secs % 60),
                format!("{}:{:02}", dur_secs / 60, dur_secs % 60),
                // Fractional ratio: the bar must follow playback sub-second, not step
                // once per second.
                widgets::media_ext::island_progress_ratio(pos_f64, dur_f64),
            )
        }
    } else {
        ("—".to_owned(), "—".to_owned(), None)
    };
    let cover_path = has_media
        .then(|| widgets::media_ext::find_cover_art(&snap.title, &snap.artist))
        .flatten();
    IslandMediaDetail {
        has_media,
        playing: snap.playing,
        position_text,
        duration_text,
        progress,
        can_seek: snap.can_seek,
        hovered: inputs.hovered_media_bar || inputs.media_scrub_ratio.is_some(),
        cover_pixels: snap.cover_pixels,
        cover_path,
        artwork_revision: snap.artwork_revision,
    }
}

fn prayer_detail(
    runtime: &mut WidgetRuntime,
    id: &str,
    inputs: &DetailInputs<'_>,
) -> IslandPrayerDetail {
    let settings = inputs.settings;
    let dark_family =
        inputs.is_dark || settings.dynamic_island_background == SurfaceBackground::TrueBlack;
    let pal = design::active_palette(dark_family);
    let mut detail = IslandPrayerDetail {
        city: runtime
            .prayer_chip_location(id, settings)
            .map(|(_, city)| city)
            .unwrap_or_default(),
        accent: pal.accent,
        configured: runtime.prayer_chip_location(id, settings).is_some(),
        ..Default::default()
    };
    if let Some(moment) = runtime.prayer_moment_for(id, settings)
        && let Some(_cache) = runtime.prayer_cache_for(id, settings)
    {
        loc::t(if moment.next_day_index == 0 {
            "Today"
        } else {
            "PrayerTomorrow"
        })
        .clone_into(&mut detail.day);
        detail.next_row = Some(moment.next.index());
        detail.current_row = moment.current_row_index;
        detail.progress = moment.progress;
        detail.accent =
            crate::dock::dynamic_island::prayer_ambient_palette(moment.period, dark_family).accent;
        detail.current = moment.progress.map_or_else(
            || moment.period.localized(),
            |v| {
                format!(
                    "{} · {}",
                    moment.period.localized(),
                    loc::t(
                        loc::Key::Percent
                            .args(&[&widgets::telemetry::culture_number(f64::from(v) * 100.0, 0)])
                    )
                )
            },
        );
        detail.countdown =
            widgets::telemetry::prayer_remaining_text(settings, moment.remaining_min);
    }
    detail
}

/// Notes the day drawer lists side by side.
const MAX_DAY_NOTES: usize = 3;

fn clock_detail(
    runtime: &mut WidgetRuntime,
    inputs: &DetailInputs<'_>,
    note_ids: &mut Vec<u64>,
) -> IslandClockDetail {
    let clock = inputs.clock;
    let info = widgets::telemetry::local_clock_info();
    let (time_text, _) = widgets::telemetry::format_clock(&info, inputs.settings);
    let weekday_text = widgets::telemetry::weekday_name(widgets::telemetry::weekday_of(
        info.year, info.month, info.day,
    ));
    let culture = loc::language();
    let date_text = widgets::telemetry::format_long_date(culture, info.year, info.month, info.day);
    let month_year_label = widgets::telemetry::format_month_year(culture, info.year, info.month);
    let (day_ratio, _, _, left_hrs) = widgets::telemetry::day_progress_metrics();
    let day_progress_text = format!(
        "{} · {}",
        widgets::day_progress_percent_text(day_ratio),
        loc::t(loc::Key::DayProgressRemaining.args(&[&left_hrs.to_string()])),
    );
    let first_day = info.first_day_of_week % 7;
    let weekday_headers =
        std::array::from_fn(|i| widgets::telemetry::weekday_short_name((first_day + i as u32) % 7));
    let days_in_mo = widgets::telemetry::days_in_month(info.year, info.month);
    let mut noted_days_mask = 0u32;
    let mut selected_day_notes = Vec::new();
    let mut day_entry_count = 0;
    note_ids.clear();
    {
        let book = runtime.reminders.book();
        for day in 1..=days_in_mo.min(31) {
            if book.has_on((info.year, info.month, day)) {
                noted_days_mask |= 1u32 << (day - 1);
            }
        }
        if let Some(sel) = clock.selected_day {
            // Newest first: an added note always shows up, and the gear opens the full list.
            let mut entries: Vec<_> = book.on_day(sel).collect();
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.id));
            day_entry_count = entries.len();
            for entry in entries.into_iter().take(MAX_DAY_NOTES) {
                note_ids.push(entry.id);
                selected_day_notes.push(IslandClockNoteEntry {
                    id: entry.id,
                    text: entry.text.clone(),
                    is_reminder: entry.kind == widgets::reminders::EntryKind::Reminder,
                });
            }
        }
    }
    let selected_day_heading = if let Some((sy, sm, sd)) = clock.selected_day {
        let wd = widgets::telemetry::weekday_of(sy, sm, sd);
        let mut heading = format!(
            "{sd} {} · {}",
            widgets::telemetry::month_name(sm),
            widgets::telemetry::weekday_name(wd),
        );
        if day_entry_count > MAX_DAY_NOTES {
            let _ = write!(heading, " · {MAX_DAY_NOTES}/{day_entry_count}");
        }
        heading
    } else {
        String::new()
    };
    IslandClockDetail {
        time_text,
        weekday_text,
        date_text,
        tz_label: info.tz_label,
        day_progress: day_ratio.clamp(0.0, 1.0),
        day_progress_text,
        month_year_label,
        weekday_headers,
        year: info.year,
        month: info.month,
        today_day: info.day,
        first_day_of_week: first_day,
        noted_days_mask,
        selected_day: clock.selected_day,
        selected_day_heading,
        selected_day_notes,
        note_draft: clock.note_draft.to_owned(),
        note_input_focused: clock.note_input_focused,
        note_placeholder: loc::t(loc::Key::CalendarAddNote).to_owned(),
        note_empty_label: loc::t(loc::Key::StickyNotesNone).to_owned(),
        note_add_label: loc::t(loc::Key::ReminderSave).to_owned(),
        hovered_day: clock.hovered_day,
        focused_day: clock.focused_day,
        hovered_close: clock.hovered_drawer_target == Some(ClockDrawerTarget::Close),
        hovered_input: clock.hovered_drawer_target == Some(ClockDrawerTarget::Input),
        hovered_add: clock.hovered_drawer_target == Some(ClockDrawerTarget::Add),
        hovered_delete_note: match clock.hovered_drawer_target {
            Some(ClockDrawerTarget::DeleteNote(idx)) => Some(idx),
            _ => None,
        },
    }
}

fn weather_detail(
    runtime: &mut WidgetRuntime,
    id: &str,
    settings: &DockSettings,
) -> IslandWeatherDetail {
    let snap = runtime.weather_snapshot_for_widget(id, settings);
    let unit = widgets::weather_unit(settings);
    let (temp_text, feels_text, range_text) = widgets::weather_display(&snap, settings);
    let available = !snap.temp_c.is_empty();
    let city_text = if snap.city.is_empty() {
        settings.weather_city_for_widget(id).unwrap_or_default()
    } else {
        snap.city.clone()
    };
    let condition_text = if snap.condition.is_empty() {
        loc::t(loc::Key::WeatherUnavailable).to_owned()
    } else {
        snap.condition.clone()
    };
    let today_range_text = if range_text.is_empty() {
        String::new()
    } else {
        let mut parts = range_text.split('/');
        let hi = parts.next().map_or("", str::trim);
        let lo = parts.next().map_or("", str::trim);
        if !hi.is_empty() && !lo.is_empty() {
            format!("↑{hi} ↓{lo}")
        } else {
            range_text
        }
    };
    let feels_like_pill = if !available || feels_text.is_empty() {
        String::new()
    } else {
        loc::t(loc::Key::WeatherFeelsLike.args(&[&feels_text]))
    };
    let humidity_pill = if snap.humidity.is_empty() {
        String::new()
    } else {
        format!("{} {}", loc::t(loc::Key::WeatherHumidity), snap.humidity)
    };
    let wind_pill = snap.formatted_wind(unit);

    // Compute global min/max across forecast days for proportional thermal bars.
    let mut span_min = f64::INFINITY;
    let mut span_max = f64::NEG_INFINITY;
    for &(hi, lo) in snap.forecast_hi_lo_c.iter().take(3) {
        if let Some(v) = lo {
            span_min = span_min.min(v);
        }
        if let Some(v) = hi {
            span_max = span_max.max(v);
        }
    }
    let span = if span_min.is_finite() && span_max.is_finite() {
        (span_max - span_min).max(1.0)
    } else {
        1.0
    };
    let forecast: Vec<IslandWeatherForecastRow> = snap
        .forecast_days
        .iter()
        .take(3)
        .enumerate()
        .map(|(i, (day, _, raw_range))| {
            let kind = snap.forecast_kinds.get(i).copied().unwrap_or(snap.kind);
            let (hi_c, lo_c) = snap
                .forecast_hi_lo_c
                .get(i)
                .copied()
                .unwrap_or((None, None));
            let (low_text, high_text) = if let (Some(lo), Some(hi)) = (lo_c, hi_c) {
                (
                    widgets::telemetry::format_temperature(lo, unit),
                    widgets::telemetry::format_temperature(hi, unit),
                )
            } else {
                let mut parts = raw_range.split('/');
                let hi = parts.next().map_or("—", str::trim).to_owned();
                let lo = parts.next().map_or("—", str::trim).to_owned();
                (lo, hi)
            };
            let (bar_start, bar_end) = match (lo_c, hi_c) {
                (Some(lo), Some(hi)) if span_min.is_finite() => (
                    ((lo - span_min) / span) as f32,
                    ((hi - span_min) / span) as f32,
                ),
                _ => (0.15, 0.85),
            };
            IslandWeatherForecastRow {
                day: day.clone(),
                kind,
                low_text,
                high_text,
                bar_start,
                bar_end,
            }
        })
        .collect();

    IslandWeatherDetail {
        available,
        kind: snap.kind,
        temp_text: if available {
            temp_text
        } else {
            "—".to_owned()
        },
        city_text,
        condition_text,
        today_range_text,
        feels_like_pill,
        humidity_pill,
        wind_pill,
        forecast_title: loc::t(loc::Key::WeatherForecast3Days).to_owned(),
        forecast,
    }
}

/// Drops status rows that only repeat the headline or subtitle. Without rows the text column
/// takes the full card width, so the one message left is not cut off.
fn drop_repeated_status_rows(spec: &mut IslandDetailSpec) {
    let labels = [
        loc::t(loc::Key::WidgetDetailStatus),
        loc::t(loc::Key::WidgetDetailState),
    ];
    let (headline, subtitle) = (&spec.headline, &spec.subtitle);
    spec.rows.retain(|row| {
        row.progress.is_some()
            || !labels.contains(&row.label.as_ref())
            || (row.value != *headline && row.value != *subtitle)
    });
}

/// Collects the expanded detail card of `id` and picks its layout.
pub(crate) fn build_detail_model(
    runtime: &mut WidgetRuntime,
    id: &str,
    inputs: &DetailInputs<'_>,
) -> DetailModel {
    let quotes = runtime.island_quotes(registry::canonical_widget_id(id), inputs.settings);
    build_model(runtime, id, inputs, quotes)
}

fn build_model(
    runtime: &mut WidgetRuntime,
    id: &str,
    inputs: &DetailInputs<'_>,
    quotes: Option<(IslandDetailSpec, Vec<widgets::island_quotes::QuoteRow>)>,
) -> DetailModel {
    let settings = inputs.settings;
    runtime.ensure_local_store_for(registry::canonical_widget_id(id));
    let (mut spec, quotes) = match quotes {
        Some((spec, rows)) => (spec, Some(rows)),
        None => (runtime.island_detail_spec(id, settings), None),
    };
    drop_repeated_status_rows(&mut spec);
    if spec.empty.is_none() {
        spec.productivity = runtime.productivity_detail(id, settings, inputs.copied_clip);
    }
    // An empty card whose own action opens the flyout needs no second button for it.
    let open_full = inputs.allow_open_full
        && spec.has_full_flyout
        && has_real_widget_flyout(id)
        && !(spec.empty.is_some() && spec.actions.iter().any(|a| a.id == "open_flyout"));
    let bottom_inset = inputs.bottom_inset;
    let canonical_id = registry::canonical_widget_id(id);
    let is_media = canonical_id == "media";
    let is_clock = canonical_id == "clock";
    let is_prayer = canonical_id == "prayer";
    let is_weather = canonical_id == "weather";
    let show_stats = inputs.notch_stats && spec.stats.is_some();
    let media = is_media.then(|| media_detail(runtime, inputs));
    let prayer = is_prayer.then(|| prayer_detail(runtime, id, inputs));
    let mut clock_note_ids = Vec::new();
    let clock = is_clock.then(|| clock_detail(runtime, inputs, &mut clock_note_ids));
    let weather = is_weather.then(|| weather_detail(runtime, id, settings));
    let pack7 = runtime.pack7_island_detail(id, settings);
    let (width, height, header) = (
        inputs.width_dips,
        inputs.height_dips,
        inputs.header_height_dips,
    );
    let stats_detail = if show_stats {
        spec.stats.as_ref()
    } else {
        None
    };
    let measured = if let Some(empty) = &spec.empty {
        let label = open_full.then(|| loc::t(loc::Key::WidgetOpenDetails));
        Some(card_kit::empty_state_layout(
            &spec,
            empty,
            label,
            width,
            bottom_inset,
        ))
    } else if let Some(rows) = quotes
        .as_ref()
        .filter(|_| matches!(canonical_id, "crypto" | "currency"))
    {
        let converter = match spec.actions.as_slice() {
            [amount, unit] if amount.id == "amount" && unit.id == "unit" => {
                Some((amount.label.as_ref(), unit.label.as_ref()))
            }
            _ => None,
        };
        let row_height = if canonical_id == "crypto" {
            card_kit::CRYPTO_ROW_H
        } else {
            card_kit::CURRENCY_ROW_H
        };
        Some(card_kit::quote_card_layout(
            width,
            bottom_inset,
            rows.len(),
            row_height,
            converter,
            open_full,
            inputs.scroll_offset,
        ))
    } else if let Some(crate::widgets::IslandDevBody::GitHubColumns { columns }) =
        spec.dev.as_ref().map(|dev| &dev.body)
    {
        let refresh_label = spec
            .actions
            .first()
            .map_or_else(|| loc::t(loc::Key::AiUsageRefresh), |a| a.label.as_ref());
        let open_label = open_full.then(|| loc::t(loc::Key::WidgetOpenDetails));
        Some(island_github_columns_layout(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            bottom_inset,
            columns,
            refresh_label,
            open_label,
        ))
    } else {
        None
    };
    let measured_height = measured.as_ref().map(|(_, height)| *height);
    let mut layout = if let Some((layout, _)) = measured {
        layout
    } else if let Some(rows) = &quotes {
        island_quote_layout(
            width,
            height,
            bottom_inset,
            rows.len(),
            spec.actions.len() + usize::from(open_full),
            inputs.scroll_offset,
        )
    } else if let Some(detail) = &spec.productivity {
        island_productivity_layout(width, height, bottom_inset, detail)
    } else if let Some(stats) = stats_detail {
        let process_count = match &stats.processes {
            widgets::IslandStatsProcesses::Ready(rows) => rows.len(),
            widgets::IslandStatsProcesses::Loading
            | widgets::IslandStatsProcesses::Empty
            | widgets::IslandStatsProcesses::Unavailable => 0,
        };
        island_notch_stats_detail_layout(
            width,
            height,
            stats.metrics.len(),
            process_count,
            process_count == 0,
            inputs.scroll_offset,
        )
    } else if let Some(live) = spec.live.as_ref() {
        island_live_detail_layout(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            height,
            bottom_inset,
            live.link.is_some(),
            spec.actions.len(),
        )
    } else if is_media {
        island_media_detail_layout(width, MEDIA_EXPANDED_HEADER_DIPS, height, bottom_inset)
    } else if is_clock {
        let drawer_count = clock
            .as_ref()
            .and_then(|c| c.selected_day.map(|_| c.selected_day_notes.len()));
        island_clock_detail_layout_with_notes(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            height,
            bottom_inset,
            drawer_count,
        )
    } else if is_prayer {
        island_clock_detail_layout(width, MEDIA_EXPANDED_HEADER_DIPS, height, bottom_inset)
    } else if is_weather {
        island_weather_detail_layout(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            height,
            bottom_inset,
            weather.as_ref().map_or(0, |w| w.forecast.len()),
        )
    } else if let Some(dev) = &spec.dev {
        let mut layout = island_dev_detail_layout(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            height,
            bottom_inset,
            spec.actions.len().min(3) + usize::from(open_full),
        );
        if let crate::widgets::IslandDevBody::GitHubList { items, .. } = &dev.body {
            let (left, top, right, bottom) = layout.title;
            let body_top = bottom + 12.0;
            let body_bottom = layout.buttons.first().map_or(layout.panel.3, |btn| btn.1) - 12.0;
            let row_h =
                ((body_bottom - body_top).max(20.0) / items.len().max(1) as f32).clamp(22.0, 30.0);
            layout.rows = (0..items.len())
                .map(|i| {
                    let y = body_top + i as f32 * row_h;
                    (left, y, right, (y + row_h).min(body_bottom))
                })
                .collect();
            // Link targets precede the ordinary footer buttons for Tab navigation.
            let title = (left + 24.0, top, (right - 140.0).max(left + 60.0), bottom);
            layout.buttons.splice(
                ..0,
                dev.body.github_links().map(|(slot, _)| {
                    if slot == 0 {
                        title
                    } else {
                        layout.rows[slot - 1]
                    }
                }),
            );
        }
        layout
    } else if let Some(ref pack7) = pack7 {
        island_pack7_detail_layout(width, header, height, bottom_inset, pack7)
    } else {
        island_detail_layout_with_bottom_inset(
            width,
            header,
            height,
            bottom_inset,
            spec.rows.len(),
            spec.actions.len().min(3) + usize::from(open_full),
        )
    };
    if let Some(measured_height) = measured_height {
        let extra = card_kit::expand_measured_panel(
            &mut layout,
            measured_height,
            height,
            inputs.maximized_progress,
        );
        if extra > 0.0 {
            if spec.empty.is_some() {
                card_kit::expand_empty_content(&mut layout, extra);
            } else if matches!(canonical_id, "crypto" | "currency") && quotes.is_some() {
                let row_height = if canonical_id == "crypto" {
                    card_kit::CRYPTO_ROW_H
                } else {
                    card_kit::CURRENCY_ROW_H
                };
                card_kit::expand_quote_content(
                    &mut layout,
                    extra,
                    row_height,
                    inputs.scroll_offset,
                );
            } else if let Some(crate::widgets::IslandDevBody::GitHubColumns { columns }) =
                spec.dev.as_ref().map(|dev| &dev.body)
            {
                card_kit::expand_github_content(&mut layout, extra, columns);
            }
        }
    }
    DetailModel {
        spec,
        quotes,
        media,
        prayer,
        clock,
        weather,
        pack7,
        show_stats,
        open_full,
        is_prayer,
        layout,
        measured_height,
        clock_note_ids,
    }
}

impl DetailModel {
    /// Scroll offset clamped to the laid-out viewport (the Notch Stats layout
    /// already clamps its own offset).
    pub(crate) fn clamp_scroll(&self, current: f32) -> f32 {
        if let Some(stats) = self.layout.notch_stats.as_ref() {
            stats.scroll_offset
        } else if let Some((_, max_scroll)) = self.layout.quote_viewport {
            current.min(max_scroll)
        } else {
            current
        }
    }

    /// Writes the surface cache key: an unchanged key skips the redraw. The
    /// caller's buffer is cleared first so its capacity is reused across renders.
    #[allow(clippy::too_many_arguments)] // every input is part of the drawn pixels
    pub(crate) fn write_cache_key(
        &self,
        key: &mut String,
        id: &str,
        dpi: f32,
        is_dark: bool,
        glass_host_active: bool,
        hovered_action: Option<usize>,
        pressed_action: Option<usize>,
        clock_hovered_drawer_target: Option<ClockDrawerTarget>,
    ) {
        key.clear();
        let (spec, open_full, layout) = (&self.spec, self.open_full, &self.layout);
        let _ = write!(
            key,
            "detail|{id}|{spec:?}|{open_full}|{layout:?}|{dpi}|{is_dark}|{glass_host_active}|{hovered_action:?}|{pressed_action:?}",
        );
        if let Some(rows) = &self.quotes {
            let _ = write!(key, "|{rows:?}");
        }
        if let Some(ref media) = self.media {
            let _ = write!(
                key,
                "|media={}|{}|{}|{}|{:?}|{}|{}|{}",
                media.has_media,
                media.playing,
                media.position_text,
                media.duration_text,
                media.progress.map(|p| (p * 200.0).round() as u32),
                media.artwork_revision,
                media.hovered,
                media.can_seek,
            );
        }
        if let Some(detail) = &self.prayer {
            let _ = write!(key, "|{detail:?}");
        }
        if let Some(ref clock) = self.clock {
            let _ = write!(
                key,
                "|clock={}|{}|{}|{}|{}|{}-{}-{}|{}|{}|{:?}|{:?}|{}|{}|{:?}|{:?}|{:?}",
                clock.time_text,
                clock.date_text,
                clock.tz_label,
                clock.day_progress_text,
                (clock.day_progress * 200.0).round() as u32,
                clock.year,
                clock.month,
                clock.today_day,
                clock.first_day_of_week,
                clock.noted_days_mask,
                clock.selected_day,
                clock.selected_day_notes,
                clock.note_draft,
                clock.note_input_focused,
                clock.hovered_day,
                clock.focused_day,
                clock_hovered_drawer_target,
            );
        }
        if let Some(ref weather) = self.weather {
            let _ = write!(
                key,
                "|weather={}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                weather.available,
                weather.kind,
                weather.temp_text,
                weather.city_text,
                weather.condition_text,
                weather.today_range_text,
                weather.feels_like_pill,
                weather.humidity_pill,
                weather.wind_pill,
                weather.forecast_title,
                weather.forecast.len(),
            );
            for day in &weather.forecast {
                let _ = write!(
                    key,
                    "|{}|{:?}|{}|{}|{:.3}|{:.3}",
                    day.day, day.kind, day.low_text, day.high_text, day.bar_start, day.bar_end,
                );
            }
        }
        if let Some(ref pack7) = self.pack7 {
            let _ = write!(key, "|pack7={pack7:?}");
        }
    }

    /// The spec as drawn: rows and generic actions trimmed to the card's slots.
    pub(crate) fn shown_spec(&self) -> IslandDetailSpec {
        let mut shown = self.spec.clone();
        shown.rows.truncate(if self.is_prayer { 6 } else { 4 });
        if self.pack7.is_none() {
            shown.actions.truncate(3);
        }
        shown
    }

    /// Draw inputs of `create_island_detail_surface` for this model.
    #[allow(clippy::too_many_arguments)] // mirrors `IslandDetailRender`
    pub(crate) fn render<'a>(
        &'a self,
        shown: &'a IslandDetailSpec,
        open_full_label: &'a str,
        dpi: f32,
        is_dark: bool,
        system_colors: Option<(Rgb, Rgb)>,
        hovered_button: Option<usize>,
        pressed_button: Option<usize>,
    ) -> IslandDetailRender<'a> {
        IslandDetailRender {
            spec: shown,
            layout: &self.layout,
            dpi,
            is_dark,
            system_colors,
            hovered_button,
            pressed_button,
            open_full_label,
            media: self.media.as_ref(),
            prayer: self.prayer.as_ref(),
            clock: self.clock.as_ref(),
            weather: self.weather.as_ref(),
            stats: if self.show_stats {
                self.spec.stats.as_ref()
            } else {
                None
            },
            quotes: self.quotes.as_deref(),
            live: shown.live.as_ref(),
            pack7: self.pack7.as_ref(),
        }
    }
}

#[cfg(test)]
mod maximized_tests {
    use super::*;

    #[test]
    fn measured_quote_model_uses_maximized_height_without_changing_its_base_measurement() {
        let settings = DockSettings::default();
        let inputs = DetailInputs {
            settings: &settings,
            is_dark: true,
            width_dips: 440.0,
            height_dips: 500.0,
            maximized_progress: 0.0,
            header_height_dips: MEDIA_EXPANDED_HEADER_DIPS,
            bottom_inset: 16.0,
            scroll_offset: 0.0,
            notch_stats: false,
            allow_open_full: false,
            copied_clip: None,
            media_scrub_ratio: None,
            hovered_media_bar: false,
            clock: ClockDetailInputs::default(),
        };
        let spec = IslandDetailSpec {
            widget_id: "crypto".to_owned(),
            title: "Crypto".to_owned(),
            headline: String::new(),
            subtitle: String::new(),
            rows: Vec::new(),
            actions: Vec::new(),
            has_full_flyout: false,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        };
        let quotes = || {
            (0..12)
                .map(|index| widgets::island_quotes::QuoteRow {
                    ticker: format!("T{index}"),
                    price: "1".to_owned(),
                    change: None,
                })
                .collect()
        };
        let mut runtime = WidgetRuntime::default();
        let expanded = build_model(
            &mut runtime,
            "crypto",
            &inputs,
            Some((spec.clone(), quotes())),
        );
        let maximized = build_model(
            &mut runtime,
            "crypto",
            &DetailInputs {
                maximized_progress: 1.0,
                ..inputs
            },
            Some((spec, quotes())),
        );
        assert_eq!(expanded.measured_height, maximized.measured_height);
        assert!((maximized.layout.panel.3 - 484.0).abs() < 0.01);
        let (_, expanded_scroll) = expanded.layout.quote_viewport.expect("expanded viewport");
        let (_, maximized_scroll) = maximized.layout.quote_viewport.expect("maximized viewport");
        assert!(maximized_scroll < expanded_scroll);
    }
}
