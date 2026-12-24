//! Applies per-widget chip layout/expansion personalization and extracts rule readings.

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    ChipLook, ChipPart, ChipPartLayout, DockSettings, OpenCodeAppearance, ScreenTimeChipStyle,
    reports_activity, reports_percentage, supports_chip_layout,
};
use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
use opentaskbar_ui::chip_look::{
    ChipLookData, ChipTail, ComposedChip, ComposedControls, ComposedMetric, MAX_COMPOSED_DETAILS,
    MAX_COMPOSED_METRICS, TailAction, permille, trend_points,
};
use opentaskbar_ui::chip_spec::{
    LucideScale, LucideStyle, ProductivityChip, WidgetChipSpec, WidgetIcon, WirelessChipState,
    bluetooth_priority_order, chip_countdown_ratio, chip_focus_hint, chip_media_hint,
    chip_storage_ratio, email_count_label, format_percent,
};

use crate::{
    FocusPhase, WidgetRuntime, awake, canonical_widget_id, kick_chip_label, telemetry,
    weather_icon_glyph_at, widget_icons, widget_screenshot,
};

/// What a visibility rule may read from a chip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChipReading {
    pub percent: Option<u8>,
    pub active: Option<bool>,
}

/// Wraps a chip in the user's part layout and, while expanded, adds its details.
/// Returns the spec unchanged when nothing applies.
#[must_use]
pub fn personalize(
    id: &str,
    spec: WidgetChipSpec,
    settings: &DockSettings,
    expanded: bool,
) -> WidgetChipSpec {
    personalize_with(id, spec, settings, expanded, Vec::new())
}

/// `extra` holds detail lines only the runtime knows.
fn personalize_with(
    id: &str,
    mut spec: WidgetChipSpec,
    settings: &DockSettings,
    expanded: bool,
    extra: Vec<(String, String)>,
) -> WidgetChipSpec {
    let Some(personal) = settings.widget_personal(id) else {
        return spec;
    };
    if let Some(order) = personal.buttons {
        spec.order_buttons(order);
    }
    let layout = personal
        .layout
        .as_ref()
        .filter(|_| supports_chip_layout(id));
    let show_details = expanded && personal.expand;
    let actions = if personal.expand {
        tail_actions(spec.unstyled(), show_details, !extra.is_empty())
    } else {
        Vec::new()
    };
    if (layout.is_none() && !show_details && actions.is_empty())
        || is_non_composable(spec.unstyled())
    {
        return spec;
    }
    let parts: Vec<ChipPart> = match layout {
        Some(layout) => layout.visible().collect(),
        None => ChipPartLayout::default().visible().collect(),
    };

    if keeps_own_chip(spec.unstyled()) {
        let details = if show_details {
            own_chip_details(id, spec.unstyled(), &parts, layout.is_some(), extra)
        } else {
            Vec::new()
        };
        let body = if layout.is_some() {
            compose(id, into_unstyled(spec), settings, parts, Vec::new())
        } else {
            spec
        };
        let tail = ChipTail { details, actions };
        if tail.is_empty() {
            return body;
        }
        return WidgetChipSpec::Styled {
            base: Box::new(body),
            look: ChipLook::Original,
            data: ChipLookData::Extended(tail),
        };
    }

    let base = into_unstyled(spec);
    let details = if show_details {
        composed_details(&base, &parts, &composed_metrics(id, &base))
    } else {
        Vec::new()
    };
    compose(id, base, settings, parts, details)
}

fn compose(
    id: &str,
    base: WidgetChipSpec,
    settings: &DockSettings,
    parts: Vec<ChipPart>,
    details: Vec<(String, String)>,
) -> WidgetChipSpec {
    let data = ChipLookData::Composed(ComposedChip {
        parts,
        icon: Some(composed_icon(id, &base, settings)),
        metrics: composed_metrics(id, &base),
        details,
        controls: composed_controls(&base),
    });
    WidgetChipSpec::Styled {
        base: Box::new(base),
        look: ChipLook::Original,
        data,
    }
}

/// The arranged `chip` as it was drawn for `base`, an earlier state of the same widget.
#[must_use]
pub fn composed_before(chip: &ComposedChip, base: &WidgetChipSpec) -> ComposedChip {
    ComposedChip {
        parts: chip.parts.clone(),
        icon: chip.icon.clone(),
        metrics: composed_metrics("", base),
        details: Vec::new(),
        controls: composed_controls(base),
    }
}

/// Whether the user arranged the parts of this widget's chip.
#[must_use]
pub fn has_layout(settings: &DockSettings, id: &str) -> bool {
    supports_chip_layout(id)
        && settings
            .widget_personal(id)
            .is_some_and(|personal| personal.layout.is_some())
}

/// Extracts the percentage and/or activity state a visibility rule may inspect.
#[must_use]
pub fn chip_reading(id: &str, spec: &WidgetChipSpec) -> ChipReading {
    let base = spec.unstyled();
    let percent = reports_percentage(id)
        .then(|| reading_percent(base))
        .flatten();
    let active = reports_activity(id).then(|| reading_active(base)).flatten();
    ChipReading { percent, active }
}

impl WidgetRuntime {
    /// `chip_spec()` plus personalization; `self.expanded_chip` names the expanded chip.
    #[must_use]
    pub fn dock_chip_spec(
        &self,
        id: &str,
        settings: &DockSettings,
        is_dark: bool,
    ) -> WidgetChipSpec {
        let spec = self.chip_spec(id, settings, is_dark);
        let expanded = self.expanded_chip.as_deref() == Some(id);
        let extra = if expanded {
            self.expansion_extra(id)
        } else {
            Vec::new()
        };
        personalize_with(id, spec, settings, expanded, extra)
    }

    /// Detail lines a chip spec does not carry, read from memory.
    pub(crate) fn expansion_extra(&self, id: &str) -> Vec<(String, String)> {
        let value = match canonical_widget_id(id) {
            "screenshot" => match widget_screenshot::last_screenshot_filename() {
                Some(name) => name,
                None => return Vec::new(),
            },
            "stopwatch" if !self.stopwatch_laps.is_empty() => {
                loc::t(loc::Key::StopwatchLapCount.arg(&self.stopwatch_laps.len().to_string()))
            }
            "focus" => match self.focus.snapshot().phase {
                FocusPhase::Focus => loc::t(loc::Key::Focus).to_owned(),
                FocusPhase::Break => loc::t(loc::Key::Break).to_owned(),
            },
            _ => return Vec::new(),
        };
        vec![(String::new(), value)]
    }
}

fn into_unstyled(spec: WidgetChipSpec) -> WidgetChipSpec {
    match spec {
        WidgetChipSpec::Styled { base, .. } | WidgetChipSpec::AiStyled { base, .. } => *base,
        other => other,
    }
}

fn is_non_composable(base: &WidgetChipSpec) -> bool {
    matches!(
        base,
        WidgetChipSpec::Email {
            signed_out: true,
            ..
        } | WidgetChipSpec::Twitch { live: Some(_), .. }
            | WidgetChipSpec::Kick { live: Some(_), .. }
            | WidgetChipSpec::Social {
                ambient: Some(_),
                ..
            }
    )
}

/// Chips with their own controls or animation. Expanding one leaves it as it is and adds
/// the details after it, so its click targets stay under the pointer.
fn keeps_own_chip(base: &WidgetChipSpec) -> bool {
    matches!(
        base,
        WidgetChipSpec::QuickSettings { .. }
            | WidgetChipSpec::Screenshot { .. }
            | WidgetChipSpec::Media { .. }
            | WidgetChipSpec::Timed { .. }
            | WidgetChipSpec::Awake { .. }
            | WidgetChipSpec::Bluetooth { .. }
            | WidgetChipSpec::PowerMode { .. }
            | WidgetChipSpec::FileDrop { .. }
    )
}

/// Buttons after a chip. Every part of the Screenshot chip already captures something, so a
/// button of its own opens the details; they offer what can be done with a capture.
fn tail_actions(base: &WidgetChipSpec, expanded: bool, has_capture: bool) -> Vec<TailAction> {
    match base {
        WidgetChipSpec::Screenshot { .. } if !expanded => vec![TailAction::Expand],
        WidgetChipSpec::Screenshot { .. } if has_capture => {
            vec![TailAction::CopyScreenshot, TailAction::OpenScreenshotFolder]
        }
        WidgetChipSpec::Screenshot { .. } => vec![TailAction::OpenScreenshotFolder],
        _ => Vec::new(),
    }
}

/// Whether chip `id` is followed by buttons even while its details are closed.
#[must_use]
pub fn has_closed_tail(settings: &DockSettings, id: &str) -> bool {
    canonical_widget_id(id) == "screenshot"
        && settings
            .widget_personal(id)
            .is_some_and(|personal| personal.expand)
}

/// Buttons an arranged chip keeps at their fixed place.
fn composed_controls(base: &WidgetChipSpec) -> ComposedControls {
    match base {
        WidgetChipSpec::Media { .. } => {
            let hint = chip_media_hint();
            ComposedControls::Transport {
                has_media: hint.has_media,
                playing: hint.playing,
            }
        }
        WidgetChipSpec::Awake { mood, .. } => ComposedControls::Switch {
            off: !mood.is_active(),
        },
        WidgetChipSpec::Screenshot { .. } => ComposedControls::Capture,
        _ => ComposedControls::None,
    }
}

/// Detail lines of a chip without placeholders and repeated rows.
pub(crate) fn expansion_lines(
    base: &WidgetChipSpec,
    extra: Vec<(String, String)>,
) -> Vec<(String, String)> {
    if matches!(base, WidgetChipSpec::Media { .. }) && !chip_media_hint().has_media {
        return Vec::new();
    }
    let mut lines = match base {
        // The buttons already name the capture modes.
        WidgetChipSpec::Screenshot { .. } => Vec::new(),
        _ => base.details_lines(),
    };
    if let WidgetChipSpec::PowerMode { source_label, .. } = base {
        lines.push((
            loc::t(loc::Key::WidgetDetailStatus).to_owned(),
            source_label.to_string(),
        ));
    }
    lines.extend(extra);
    let mut out: Vec<(String, String)> = Vec::with_capacity(lines.len());
    for (label, value) in lines {
        // A live stream has no length: "Live / " becomes "Live".
        let value = value.trim_matches(|c: char| c.is_whitespace() || matches!(c, '/' | '·'));
        let line = (label.trim().to_owned(), value.to_owned());
        if value.chars().any(|c| !matches!(c, '-' | '–' | '—')) && !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// Details of a chip from [`keeps_own_chip`]: what it does not already show in full.
fn own_chip_details(
    id: &str,
    base: &WidgetChipSpec,
    parts: &[ChipPart],
    arranged: bool,
    extra: Vec<(String, String)>,
) -> Vec<(String, String)> {
    // These chips trim long names or show no words at all, so every line helps.
    let keep_all = matches!(
        base,
        WidgetChipSpec::Media { .. }
            | WidgetChipSpec::Bluetooth { .. }
            | WidgetChipSpec::QuickSettings { .. }
    );
    // The original timer chip shows its state as an icon only.
    let show_text = parts.contains(&ChipPart::Text)
        && (arranged || !matches!(base, WidgetChipSpec::Timed { .. }));
    let show_value = parts.contains(&ChipPart::Value);
    let metrics = composed_metrics(id, base);
    expansion_lines(base, extra)
        .into_iter()
        .filter(|(_, value)| keep_all || !already_shown(&metrics, show_text, show_value, value))
        .take(MAX_COMPOSED_DETAILS)
        .collect()
}

fn already_shown(
    metrics: &[ComposedMetric],
    show_text: bool,
    show_value: bool,
    value: &str,
) -> bool {
    metrics.iter().any(|metric| {
        (show_value && !metric.value.is_empty() && metric.value.trim() == value)
            || (show_text && !metric.text.is_empty() && metric.text.trim() == value)
    })
}

fn composed_details(
    base: &WidgetChipSpec,
    parts: &[ChipPart],
    metrics: &[ComposedMetric],
) -> Vec<(String, String)> {
    let show_text = parts.contains(&ChipPart::Text);
    let show_value = parts.contains(&ChipPart::Value);
    base.details_lines()
        .into_iter()
        .filter_map(|(label, value)| {
            let label = label.trim().to_owned();
            let value = value.trim().to_owned();
            if value.is_empty() || already_shown(metrics, show_text, show_value, &value) {
                None
            } else {
                Some((label, value))
            }
        })
        .take(MAX_COMPOSED_DETAILS)
        .collect()
}

fn composed_icon(id: &str, base: &WidgetChipSpec, settings: &DockSettings) -> WidgetIcon {
    match base {
        WidgetChipSpec::Crypto { icon, .. }
        | WidgetChipSpec::StockMarket { icon, .. }
        | WidgetChipSpec::Simple { icon, .. }
        | WidgetChipSpec::Custom { icon, .. }
        | WidgetChipSpec::Icon { icon, .. } => return icon.clone(),
        WidgetChipSpec::Weather { kind, .. } => {
            let night = base
                .atmosphere()
                .is_some_and(SurfaceAtmosphere::is_clear_night);
            return WidgetIcon::Glyph(weather_icon_glyph_at(*kind, night));
        }
        _ => {}
    }
    let base_id = id.split_once('@').map_or(id, |(prefix, _)| prefix);
    let canonical = canonical_widget_id(base_id);
    if let Some(lucide) = default_lucide_icon(canonical) {
        return widget_icons::resolve_widget_icon(canonical, settings, lucide);
    }
    widget_icons::resolve_widget_icon(canonical, settings, default_glyph_icon(canonical))
}

fn default_lucide_icon(canonical: &str) -> Option<WidgetIcon> {
    let (name, scale, style) = match canonical {
        "quicknotes" => ("IconEdit", LucideScale::ThreeQuarter, LucideStyle::Outline),
        "todo" => ("IconCheck", LucideScale::ThreeQuarter, LucideStyle::Outline),
        "filedrop" => (
            "IconFolder",
            LucideScale::ThreeQuarter,
            LucideStyle::Outline,
        ),
        "clipboardhistory" => (
            "IconDuplicate",
            LucideScale::ThreeQuarter,
            LucideStyle::Outline,
        ),
        "currency" => (
            "IconRotate",
            LucideScale::ThreeQuarter,
            LucideStyle::Outline,
        ),
        "crypto" => ("IconZap", LucideScale::ThreeQuarter, LucideStyle::Outline),
        "stockmarket" => (
            "IconStockCandles",
            LucideScale::ThreeQuarter,
            LucideStyle::Outline,
        ),
        "githubactivity" => ("IconGitHub", LucideScale::ThreeQuarter, LucideStyle::Fill),
        "gitstatus" => (
            "IconTerminal",
            LucideScale::ThreeQuarter,
            LucideStyle::Outline,
        ),
        "email" => ("IconBell", LucideScale::ThreeQuarter, LucideStyle::Outline),
        _ => return None,
    };
    Some(WidgetIcon::Lucide { name, scale, style })
}

fn default_glyph_icon(canonical: &str) -> WidgetIcon {
    let code = match canonical {
        "clock" | "countdown" => 0xE823,
        "worldclock" => 0xE774,
        "weather" => 0xE753,
        "currency" => 0xE8D4,
        "crypto" => 0xE945,
        "stockmarket" | "stats" => 0xE9D9,
        "prayer" => 0xE708,
        "dayprogress" | "stopwatch" => 0xE916,
        "weekprogress" => 0xE8C0,
        "monthprogress" => 0xE8BF,
        "yearprogress" => 0xE81E,
        "focus" => 0xE7C1,
        "netspeed" => 0xE968,
        "battery" => 0xE850,
        "bluetoothbattery" => 0xE702,
        "storage" => 0xE7B8,
        "media" => 0xE768,
        "audio" => 0xE767,
        "brightness" => 0xE706,
        "quicksettings" => 0xE713,
        "quicknotes" => 0xE70B,
        "todo" => 0xE8FB,
        "filedrop" | "stacks" => 0xE8B7,
        "clipboardhistory" => 0xE8C8,
        "gitstatus" => 0xE756,
        "githubactivity" => 0xE77B,
        "email" => 0xE7F4,
        "screenshot" => 0xE7C3,
        "groups" => 0xF0E2,
        "keyboard" => 0xE765,
        "awake" => awake::AWAKE_GLYPH,
        "dev_plausible" => 0xE9D2,
        "dev_datafast" => 0xE9F9,
        "dev_dub" => 0xE71B,
        "social_youtube" => 0xE714,
        "powermode" => 0xEC4A,
        _ => 0xE8A5,
    };
    WidgetIcon::Glyph(code)
}

fn metric(
    text: impl Into<String>,
    value: impl Into<String>,
    share: Option<f32>,
    trend: Vec<u16>,
) -> ComposedMetric {
    ComposedMetric {
        text: text.into(),
        value: value.into(),
        share: share.filter(|r| r.is_finite()).map(permille),
        trend,
    }
}

fn composed_metrics(id: &str, base: &WidgetChipSpec) -> Vec<ComposedMetric> {
    let unavailable = || loc::t(loc::Key::SystemDataUnavailable).to_owned();
    match base {
        WidgetChipSpec::Styled { base, .. } | WidgetChipSpec::AiStyled { base, .. } => {
            composed_metrics(id, base)
        }
        WidgetChipSpec::Clock { time, date, .. } => vec![metric(date, time, None, Vec::new())],
        WidgetChipSpec::WorldClock { code, time, .. } => vec![metric(code, time, None, Vec::new())],
        WidgetChipSpec::Weather {
            available,
            icon_only,
            temp,
            place,
            condition,
            ..
        } => {
            let (primary, secondary) = if *available {
                (temp, condition)
            } else {
                (condition, place)
            };
            let text = if *icon_only { "" } else { secondary.as_str() };
            vec![metric(text, primary, None, Vec::new())]
        }
        WidgetChipSpec::Currency {
            pair, rate, status, ..
        } => vec![metric(
            pair,
            rate.as_deref().unwrap_or(status),
            None,
            Vec::new(),
        )],
        WidgetChipSpec::Crypto {
            symbol,
            price,
            status,
            ..
        } => vec![metric(
            symbol,
            price.as_deref().unwrap_or(status),
            None,
            Vec::new(),
        )],
        WidgetChipSpec::StockMarket {
            symbol,
            price,
            freshness,
            status,
            ..
        } => vec![metric(
            freshness.as_deref().unwrap_or(symbol),
            price.as_deref().unwrap_or(status),
            None,
            Vec::new(),
        )],
        WidgetChipSpec::Prayer {
            available,
            next_name,
            next_time,
            countdown,
            city,
            status,
            ..
        } => {
            if *available {
                vec![metric(
                    countdown.as_deref().unwrap_or(next_name),
                    next_time,
                    None,
                    Vec::new(),
                )]
            } else {
                vec![metric(
                    city,
                    status.clone().unwrap_or_else(unavailable),
                    None,
                    Vec::new(),
                )]
            }
        }
        WidgetChipSpec::Markets {
            available,
            symbol,
            price,
            delta,
            status,
            ..
        } => {
            if *available {
                vec![metric(format!("{symbol} {delta}"), price, None, Vec::new())]
            } else {
                vec![metric(
                    symbol,
                    status.clone().unwrap_or_else(unavailable),
                    None,
                    Vec::new(),
                )]
            }
        }
        WidgetChipSpec::DayProgress {
            ratio,
            percent,
            unit,
            ..
        } => vec![metric(unit, percent, Some(*ratio), Vec::new())],
        WidgetChipSpec::Timed {
            is_focus,
            running,
            text,
        } => {
            let secondary = if *running {
                loc::t(loc::Key::WidgetDetailRunning)
            } else if *is_focus {
                loc::t(loc::Key::WidgetDetailPaused)
            } else {
                ""
            };
            // The same side values the original chips draw their progress from.
            let share = match canonical_widget_id(id) {
                "countdown" => Some(chip_countdown_ratio()),
                "focus" => Some(chip_focus_hint().1),
                _ => None,
            };
            vec![metric(secondary, text, share, Vec::new())]
        }
        WidgetChipSpec::SystemStats {
            columns, histories, ..
        } => {
            if columns.is_empty() {
                return vec![metric("", unavailable(), None, Vec::new())];
            }
            columns
                .iter()
                .take(MAX_COMPOSED_METRICS)
                .enumerate()
                .map(|(index, column)| {
                    let trend = histories
                        .get(index)
                        .map(|history| trend_points(history.iter().map(|&v| f64::from(v))))
                        .unwrap_or_default();
                    metric(column.label, &column.value_text, Some(column.ratio), trend)
                })
                .collect()
        }
        WidgetChipSpec::NetSpeed {
            down,
            up,
            down_history,
            up_history,
            down_ratio,
            up_ratio,
            ..
        } => vec![
            metric(
                loc::t("NetworkDownload"),
                down,
                Some(*down_ratio),
                trend_points(down_history.iter().map(|&v| f64::from(v))),
            ),
            metric(
                loc::t("NetworkUpload"),
                up,
                Some(*up_ratio),
                trend_points(up_history.iter().map(|&v| f64::from(v))),
            ),
        ],
        WidgetChipSpec::BatteryLiquid {
            present,
            percent,
            charging,
            ..
        } => vec![metric(
            if *charging {
                loc::t(loc::Key::Charging)
            } else {
                ""
            },
            if *present {
                format_percent(*percent)
            } else {
                loc::t(loc::Key::WidgetDetailNoBattery).to_owned()
            },
            (*present).then_some(*percent as f32 / 100.0),
            Vec::new(),
        )],
        WidgetChipSpec::Bluetooth { devices, .. } => {
            if devices.is_empty() {
                return vec![metric("", unavailable(), None, Vec::new())];
            }
            bluetooth_priority_order(devices)
                .into_iter()
                .filter_map(|index| devices.get(index))
                .take(MAX_COMPOSED_METRICS)
                .map(|dev| {
                    let connected = dev.state != WirelessChipState::Disconnected;
                    let value = if connected {
                        format_percent(dev.percent)
                    } else {
                        "—".to_owned()
                    };
                    metric(
                        telemetry::bluetooth_kind_label(dev.kind),
                        value,
                        connected.then_some(dev.percent as f32 / 100.0),
                        Vec::new(),
                    )
                })
                .collect()
        }
        WidgetChipSpec::Storage {
            drives, entries, ..
        } => {
            if !entries.is_empty() {
                let single = entries.len() == 1;
                return entries
                    .iter()
                    .take(MAX_COMPOSED_METRICS)
                    .map(|entry| {
                        let value = if single {
                            &entry.metric_text
                        } else {
                            &entry.compact_text
                        };
                        metric(&entry.letter, value, Some(entry.used_ratio), Vec::new())
                    })
                    .collect();
            }
            if !drives.is_empty() {
                return drives
                    .iter()
                    .take(MAX_COMPOSED_METRICS)
                    .map(|(letter, usage)| {
                        metric(letter, usage, chip_storage_ratio(letter), Vec::new())
                    })
                    .collect();
            }
            vec![metric("", unavailable(), None, Vec::new())]
        }
        WidgetChipSpec::ScreenTime {
            style,
            total,
            secondary,
            goal_ratio_permille,
            ..
        } => {
            let share = (*goal_ratio_permille > 0)
                .then_some((*goal_ratio_permille as f32 / 1000.0).clamp(0.0, 1.0));
            if *style == ScreenTimeChipStyle::Remaining && !secondary.is_empty() {
                vec![metric(
                    loc::t(loc::Key::WidgetScreenTime),
                    secondary.as_ref(),
                    share,
                    Vec::new(),
                )]
            } else {
                let text = if secondary.is_empty() {
                    loc::t(loc::Key::WidgetScreenTime)
                } else {
                    secondary.as_ref()
                };
                vec![metric(text, total.as_ref(), share, Vec::new())]
            }
        }
        WidgetChipSpec::Media {
            title,
            artist,
            position_text,
            duration_text,
            progress,
        } => {
            let secondary = if !artist.trim().is_empty() {
                artist.clone()
            } else if duration_text.is_empty() {
                position_text.clone()
            } else {
                format!("{position_text} / {duration_text}")
            };
            // Without a length there is no progress to draw.
            let share = (!duration_text.is_empty()).then_some(*progress);
            vec![metric(secondary, title, share, Vec::new())]
        }
        WidgetChipSpec::Audio { volume, muted } => vec![metric(
            if *muted {
                loc::t(loc::Key::WidgetDetailMuted)
            } else {
                ""
            },
            format_percent(*volume),
            Some(if *muted { 0.0 } else { *volume as f32 / 100.0 }),
            Vec::new(),
        )],
        WidgetChipSpec::Brightness { percent, .. } => vec![metric(
            loc::t(loc::Key::WidgetBrightness),
            percent.map_or_else(unavailable, |p| format_percent(u32::from(p))),
            percent.map(|p| f32::from(p) / 100.0),
            Vec::new(),
        )],
        WidgetChipSpec::QuickSettings { .. } => {
            base.details_lines().into_iter().next().map_or_else(
                || vec![metric("", unavailable(), None, Vec::new())],
                |(label, value)| vec![metric(label, value, None, Vec::new())],
            )
        }
        // One per capture button, in their order on the chip.
        WidgetChipSpec::Screenshot {
            region_label,
            window_label,
            fullscreen_label,
        } => [region_label, window_label, fullscreen_label]
            .into_iter()
            .map(|name| metric(*name, "", None, Vec::new()))
            .collect(),
        WidgetChipSpec::Keyboard { code, display_name } => {
            vec![metric(display_name, code, None, Vec::new())]
        }
        WidgetChipSpec::Email {
            address,
            unread_count,
            signed_out,
            sign_in_label,
            ..
        } => {
            if *signed_out {
                vec![metric("", *sign_in_label, None, Vec::new())]
            } else {
                vec![metric(
                    email_count_label(*unread_count),
                    address,
                    None,
                    Vec::new(),
                )]
            }
        }
        WidgetChipSpec::Todo {
            active_task,
            remaining_label,
            has_remaining,
        } => vec![metric(
            if *has_remaining {
                remaining_label.as_str()
            } else {
                ""
            },
            active_task,
            None,
            Vec::new(),
        )],
        WidgetChipSpec::FileDrop {
            count_label,
            types_summary,
        } => vec![metric(types_summary, count_label, None, Vec::new())],
        WidgetChipSpec::AiDual {
            rows,
            session_row,
            percent,
            ..
        } => rows.get(*session_row).or_else(|| rows.first()).map_or_else(
            || vec![metric("", unavailable(), None, Vec::new())],
            |(label, used, _, _)| {
                let shown = used.map(|used| percent.bar_ratio(used));
                let value = shown.map_or_else(unavailable, |ratio| {
                    format_percent(u32::from(ratio_to_percent(ratio)))
                });
                vec![metric(label, value, shown, Vec::new())]
            },
        ),
        WidgetChipSpec::AiOpenCode {
            columns,
            appearance,
            ..
        } => {
            if columns.is_empty() {
                return vec![metric("", unavailable(), None, Vec::new())];
            }
            let mode = open_code_percent_mode(*appearance);
            columns
                .iter()
                .take(MAX_COMPOSED_METRICS)
                .map(|(label, pct, used, _, _)| {
                    let shown = used.map(|used| mode.bar_ratio(used));
                    metric(label, pct, shown, Vec::new())
                })
                .collect()
        }
        WidgetChipSpec::AiCopilot {
            value_text,
            meta_text,
            used,
            ..
        } => vec![metric(
            meta_text,
            value_text,
            used.map(opentaskbar_design::remaining_quota_ratio),
            Vec::new(),
        )],
        WidgetChipSpec::AiBalance {
            credit_ratio,
            name,
            value_text,
            ..
        } => vec![metric(*name, value_text, *credit_ratio, Vec::new())],
        WidgetChipSpec::Twitch { label, live, .. } => match live {
            Some(pill) => vec![metric(&pill.viewers, &pill.channel, None, Vec::new())],
            None => vec![metric(
                loc::t(loc::Key::WidgetTwitch),
                label,
                None,
                Vec::new(),
            )],
        },
        WidgetChipSpec::Kick {
            live_count,
            configured,
            channel_count,
            primary_viewers,
            primary_followers,
            live,
        } => match live {
            Some(pill) => vec![metric(&pill.viewers, &pill.channel, None, Vec::new())],
            None => vec![metric(
                loc::t(loc::Key::WidgetKick),
                kick_chip_label(
                    *configured,
                    *live_count,
                    *channel_count,
                    *primary_viewers,
                    *primary_followers,
                ),
                None,
                Vec::new(),
            )],
        },
        WidgetChipSpec::Analytics {
            label, value_text, ..
        } => vec![metric(label, value_text, None, Vec::new())],
        WidgetChipSpec::Social {
            label,
            value_text,
            playback,
            ambient: Some(_),
            ..
        } => vec![metric(
            playback.as_ref().map_or("", |pill| pill.elapsed.as_str()),
            if label.is_empty() { value_text } else { label },
            playback
                .as_ref()
                .map(|pill| f32::from(pill.ratio_permille) / 1000.0),
            Vec::new(),
        )],
        WidgetChipSpec::Social {
            label, value_text, ..
        } => vec![metric(label, value_text, None, Vec::new())],
        WidgetChipSpec::SocialFollowers {
            handle,
            primary_count,
            secondary_count,
            ..
        } => {
            let value = match secondary_count {
                Some(sec) => format!("{sec} · {primary_count}"),
                None => primary_count.clone(),
            };
            vec![metric(handle, value, None, Vec::new())]
        }
        WidgetChipSpec::Simple { top, bottom, .. } => vec![metric(bottom, top, None, Vec::new())],
        WidgetChipSpec::Icon { .. } => vec![metric("", "", None, Vec::new())],
        WidgetChipSpec::Custom {
            label,
            value,
            ratio,
            ..
        } => vec![metric(label, value, *ratio, Vec::new())],
        WidgetChipSpec::GitHubPrIssues { prs, issues, .. } => {
            vec![metric(issues, prs, None, Vec::new())]
        }
        WidgetChipSpec::GitHubStars {
            stars,
            delta,
            sparkline,
            ..
        } => vec![metric(
            delta.as_deref().unwrap_or_default(),
            stars,
            None,
            trend_points(sparkline.iter().map(|&v| f64::from(v))),
        )],
        WidgetChipSpec::Heatmap { summary_lines, .. } => summary_lines.first().map_or_else(
            || vec![metric("", unavailable(), None, Vec::new())],
            |(label, value)| vec![metric(label, value, None, Vec::new())],
        ),
        WidgetChipSpec::IslandDevPill {
            primary,
            secondary,
            progress,
            ..
        } => vec![metric(
            secondary.as_deref().unwrap_or_default(),
            primary,
            *progress,
            Vec::new(),
        )],
        WidgetChipSpec::IslandProductivity(chip) => {
            let (primary, secondary) = chip.summary();
            vec![metric(secondary, primary, None, Vec::new())]
        }
        WidgetChipSpec::Awake {
            label, remaining, ..
        } => match remaining {
            Some(rem) => vec![metric(*label, rem, None, Vec::new())],
            None => vec![metric("", *label, None, Vec::new())],
        },
        WidgetChipSpec::PowerMode {
            mode,
            label,
            available,
            ..
        } => vec![metric(
            loc::t(loc::Key::WidgetPowerMode),
            if *available {
                label.to_string()
            } else {
                unavailable()
            },
            available.then_some(mode.gauge_ratio()),
            Vec::new(),
        )],
    }
}

fn ratio_to_percent(ratio: f32) -> u8 {
    (ratio.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Which share the period texts of the coding quota chip print: its bar look counts down,
/// every other look counts up.
fn open_code_percent_mode(appearance: OpenCodeAppearance) -> telemetry::AiPercentMode {
    if appearance.resolved() == OpenCodeAppearance::Bars {
        telemetry::AiPercentMode::Remaining
    } else {
        telemetry::AiPercentMode::Used
    }
}

/// The printed percentage of the quota window closest to its limit.
fn quota_reading(
    used: impl Iterator<Item = Option<f32>>,
    mode: telemetry::AiPercentMode,
) -> Option<u8> {
    used.flatten()
        .filter(|used| used.is_finite())
        .max_by(f32::total_cmp)
        .map(|used| ratio_to_percent(mode.bar_ratio(used)))
}

fn reading_percent(base: &WidgetChipSpec) -> Option<u8> {
    match base {
        WidgetChipSpec::SystemStats { columns, .. } => columns
            .iter()
            .filter(|column| column.ratio.is_finite())
            .map(|column| ratio_to_percent(column.ratio))
            .max(),
        WidgetChipSpec::BatteryLiquid {
            present, percent, ..
        } => (*present).then_some((*percent).min(100) as u8),
        WidgetChipSpec::Bluetooth { devices, .. } => devices
            .iter()
            .filter(|device| device.state != WirelessChipState::Disconnected)
            .map(|device| device.percent.min(100) as u8)
            .min(),
        WidgetChipSpec::Audio { volume, muted } => {
            Some(if *muted { 0 } else { (*volume).min(100) as u8 })
        }
        WidgetChipSpec::Brightness { percent, .. } => percent.map(|p| p.min(100)),
        WidgetChipSpec::DayProgress { ratio, .. } => {
            ratio.is_finite().then(|| ratio_to_percent(*ratio))
        }
        WidgetChipSpec::AiDual { rows, percent, .. } => {
            quota_reading(rows.iter().map(|(_, used, _, _)| *used), *percent)
        }
        WidgetChipSpec::AiOpenCode {
            columns,
            appearance,
            ..
        } => quota_reading(
            columns.iter().map(|(_, _, used, _, _)| *used),
            open_code_percent_mode(*appearance),
        ),
        WidgetChipSpec::AiCopilot { used, .. } => {
            quota_reading(std::iter::once(*used), telemetry::AiPercentMode::Remaining)
        }
        WidgetChipSpec::AiBalance { credit_ratio, .. } => (*credit_ratio)
            .filter(|r| r.is_finite())
            .map(ratio_to_percent),
        WidgetChipSpec::Custom { ratio, .. } => {
            (*ratio).filter(|r| r.is_finite()).map(ratio_to_percent)
        }
        _ => None,
    }
}

fn reading_active(base: &WidgetChipSpec) -> Option<bool> {
    match base {
        WidgetChipSpec::Media { title, .. } => Some(!title.trim().is_empty()),
        WidgetChipSpec::Timed { running, .. } => Some(*running),
        WidgetChipSpec::Awake { mood, .. }
        | WidgetChipSpec::IslandProductivity(ProductivityChip::Awake { mood, .. }) => {
            Some(mood.is_active())
        }
        WidgetChipSpec::Email {
            unread_count,
            signed_out,
            ..
        } => {
            if *signed_out {
                None
            } else {
                unread_count.map(|count| count > 0)
            }
        }
        WidgetChipSpec::Todo { has_remaining, .. } => Some(*has_remaining),
        WidgetChipSpec::FileDrop {
            count_label,
            types_summary,
        } => {
            if !types_summary.trim().is_empty() {
                Some(true)
            } else if count_label == loc::t(loc::Key::FileDropEmpty) {
                Some(false)
            } else {
                None
            }
        }
        WidgetChipSpec::Twitch {
            live_count,
            configured,
            live,
            ..
        }
        | WidgetChipSpec::Kick {
            live_count,
            configured,
            live,
            ..
        } => {
            if live.is_some() || *live_count > 0 {
                Some(true)
            } else if *configured {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::{
        ClockAppearance, ClockDateLayout, PeriodProgressChipMode, QuickSettingsGroup,
        SystemStatsAppearance, WirelessBatteryAppearance,
    };
    use opentaskbar_ui::atmosphere::{CaffeineMood, SkyTime};
    use opentaskbar_ui::chip_spec::{
        BluetoothChipDevice, SystemStatColumn, WirelessBatterySizeTier,
    };
    use telemetry::{BluetoothDeviceKind, EmailProvider};

    fn sample_clock() -> WidgetChipSpec {
        WidgetChipSpec::Clock {
            layout: ClockDateLayout::Beside,
            appearance: ClockAppearance::Original,
            sky_time: SkyTime::from_minutes(14 * 60 + 30),
            time: "14:30".into(),
            date: "Dec 24".into(),
            weekday: "Thu".into(),
            hour: 14,
            minute: 30,
            second: None,
            day: 24,
            month_short: "Dec".into(),
            weekday_full: "Thursday".into(),
            year: 2026,
            tz_label: "UTC".into(),
            numeric_date: false,
            font: None,
        }
    }

    fn sample_stats() -> WidgetChipSpec {
        WidgetChipSpec::SystemStats {
            columns: vec![
                SystemStatColumn {
                    label: "CPU",
                    value_text: "42%".into(),
                    ratio: 0.42,
                    bar_color: (80, 160, 255),
                    warm_text: false,
                },
                SystemStatColumn {
                    label: "RAM",
                    value_text: "71%".into(),
                    ratio: 0.71,
                    bar_color: (80, 200, 120),
                    warm_text: false,
                },
            ],
            appearance: SystemStatsAppearance::Original,
            alert_colors: false,
            temp_text: None,
            temp_alert: 0,
            histories: vec![vec![0.3, 0.4, 0.42], vec![]],
        }
    }

    fn sample_battery(present: bool, percent: u32, charging: bool) -> WidgetChipSpec {
        WidgetChipSpec::BatteryLiquid {
            present,
            percent,
            charging,
            wave_phase: 0.0,
        }
    }

    /// The ten widgets with their own controls or animation.
    fn own_chips() -> Vec<(&'static str, WidgetChipSpec)> {
        let timed = |is_focus, running| WidgetChipSpec::Timed {
            is_focus,
            running,
            text: "04:10".into(),
        };
        vec![
            (
                "media",
                WidgetChipSpec::Media {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    position_text: "0:10".into(),
                    duration_text: "3:00".into(),
                    progress: 0.1,
                },
            ),
            (
                "quicksettings",
                WidgetChipSpec::QuickSettings {
                    pills: [
                        ("Wi-Fi".into(), true),
                        ("Bluetooth".into(), true),
                        ("Night light".into(), false),
                    ],
                    order: QuickSettingsGroup::ALL,
                },
            ),
            (
                "screenshot",
                WidgetChipSpec::Screenshot {
                    region_label: "Region",
                    window_label: "Window",
                    fullscreen_label: "Full screen",
                },
            ),
            (
                "awake",
                WidgetChipSpec::Awake {
                    mood: CaffeineMood::Off,
                    label: "Off",
                    remaining: None,
                    keep_display: false,
                },
            ),
            (
                "bluetoothbattery",
                WidgetChipSpec::Bluetooth {
                    appearance: WirelessBatteryAppearance::Classic,
                    tier: WirelessBatterySizeTier::Compact,
                    devices: vec![
                        BluetoothChipDevice::simple(
                            "d1",
                            "Mouse",
                            BluetoothDeviceKind::Mouse,
                            80,
                            WirelessChipState::Normal,
                        ),
                        BluetoothChipDevice::simple(
                            "d2",
                            "Headset",
                            BluetoothDeviceKind::Headphones,
                            22,
                            WirelessChipState::Low,
                        ),
                    ],
                },
            ),
            (
                "powermode",
                WidgetChipSpec::PowerMode {
                    mode: opentaskbar_ui::chip_spec::PowerModeChipLevel::Balanced,
                    appearance: opentaskbar_core::settings::PowerModeAppearance::GaugeLabel,
                    color_emphasis: false,
                    label: "Balanced".into(),
                    source_label: "Plugged in".into(),
                    available: true,
                },
            ),
            ("stopwatch", timed(false, true)),
            ("countdown", timed(false, false)),
            ("focus", timed(true, true)),
            (
                "filedrop",
                WidgetChipSpec::FileDrop {
                    count_label: "3 files".into(),
                    types_summary: "PDF, PNG".into(),
                },
            ),
        ]
    }

    /// Runs `check` while a media session is playing.
    fn with_playing_media(check: impl FnOnce()) {
        use opentaskbar_ui::chip_spec::{MediaChipHint, set_chip_media_hint};
        let previous = chip_media_hint();
        set_chip_media_hint(MediaChipHint {
            has_media: true,
            playing: true,
            ..MediaChipHint::default()
        });
        check();
        set_chip_media_hint(previous);
    }

    fn composed(spec: &WidgetChipSpec) -> Option<&ComposedChip> {
        match spec {
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(chip),
                ..
            } => Some(chip),
            _ => None,
        }
    }

    fn extension(spec: &WidgetChipSpec) -> Option<&[(String, String)]> {
        spec.tail()
            .map(|tail| tail.details.as_slice())
            .filter(|details| !details.is_empty())
    }

    #[test]
    fn arranged_chips_keep_their_buttons() {
        with_playing_media(|| {
            let mut settings = DockSettings::default();
            for (id, spec) in own_chips() {
                settings.set_chip_part_layout(id, Some(ChipPartLayout::default()));
                let out = personalize(id, spec, &settings, false);
                if id == "quicksettings" {
                    assert!(!has_layout(&settings, id) && composed(&out).is_none());
                    continue;
                }
                assert!(has_layout(&settings, id), "{id}");
                let chip = composed(&out).expect(id);
                let controls = match id {
                    "media" => ComposedControls::Transport {
                        has_media: true,
                        playing: true,
                    },
                    "awake" => ComposedControls::Switch { off: true },
                    "screenshot" => ComposedControls::Capture,
                    _ => ComposedControls::None,
                };
                assert_eq!(chip.controls, controls, "{id}");
                assert!(chip.details.is_empty(), "{id}");
                let metrics = match id {
                    "screenshot" => 3,
                    "bluetoothbattery" => 2,
                    _ => 1,
                };
                assert_eq!(chip.metrics.len(), metrics, "{id}");
            }
        });
    }

    #[test]
    fn expanding_a_chip_with_its_own_controls_leaves_its_body_alone() {
        with_playing_media(|| {
            for arranged in [false, true] {
                let mut settings = DockSettings::default();
                for (id, spec) in own_chips() {
                    if arranged {
                        settings.set_chip_part_layout(id, Some(ChipPartLayout::default()));
                    }
                    // Without the opt-in nothing expands.
                    let resting = personalize(id, spec.clone(), &settings, true);
                    assert!(extension(&resting).is_none(), "{id}");

                    settings.set_widget_expand(id, true);
                    let collapsed = personalize(id, spec.clone(), &settings, false);
                    assert_eq!(
                        format!("{:?}", collapsed.body()),
                        format!("{resting:?}"),
                        "{id}"
                    );
                    // Only Screenshot needs a button to open its details.
                    let closed = collapsed.tail().map(|tail| tail.actions.clone());
                    let expected = (id == "screenshot").then(|| vec![TailAction::Expand]);
                    assert_eq!(closed, expected, "{id}");
                    assert_eq!(has_closed_tail(&settings, id), closed.is_some(), "{id}");
                    let expanded = personalize(id, spec, &settings, true);
                    assert_eq!(
                        format!("{:?}", expanded.body()),
                        format!("{resting:?}"),
                        "{id} arranged {arranged}"
                    );
                    // The last capture and the laps of a timer come from the runtime, and an
                    // arranged running timer already shows its state.
                    if id == "screenshot" || (arranged && matches!(id, "stopwatch" | "focus")) {
                        assert!(extension(&expanded).is_none(), "{id}");
                        continue;
                    }
                    let details = extension(&expanded)
                        .unwrap_or_else(|| panic!("{id} arranged {arranged} has no details"));
                    assert!((1..=MAX_COMPOSED_DETAILS).contains(&details.len()), "{id}");
                    for (index, line) in details.iter().enumerate() {
                        assert!(!line.1.trim().is_empty(), "{id}");
                        assert!(!details[..index].contains(line), "{id}");
                    }
                }
            }
        });
    }

    #[test]
    fn screenshot_details_offer_only_what_exists() {
        let mut settings = DockSettings::default();
        settings.set_widget_expand("screenshot", true);
        let (_, spec) = own_chips()
            .into_iter()
            .find(|(id, _)| *id == "screenshot")
            .expect("screenshot sample");
        let open = |extra| personalize_with("screenshot", spec.clone(), &settings, true, extra);

        // Nothing was captured yet: there is no name to show and nothing to copy.
        let empty = open(Vec::new());
        let tail = empty.tail().expect("the folder can always be opened");
        assert_eq!(tail.details, [] as [(String, String); 0]);
        assert_eq!(tail.actions, [TailAction::OpenScreenshotFolder]);

        let name = "Screenshot_20261224.png";
        let captured = open(vec![(String::new(), name.to_owned())]);
        let tail = captured.tail().expect("details of the last capture");
        assert_eq!(tail.details, [(String::new(), name.to_owned())]);
        assert_eq!(
            tail.actions,
            [TailAction::CopyScreenshot, TailAction::OpenScreenshotFolder]
        );
    }

    #[test]
    fn the_quick_settings_order_reaches_every_look_of_the_dock_chip_only() {
        use QuickSettingsGroup::{Bluetooth, NightLight, Panel, WiFi};
        let chosen = [Panel, NightLight, Bluetooth, WiFi];
        let shown = |spec: &WidgetChipSpec| match spec.body() {
            WidgetChipSpec::QuickSettings { order, .. } => *order,
            WidgetChipSpec::Styled {
                base,
                data: ChipLookData::Controls { order, .. },
                ..
            } => {
                let WidgetChipSpec::QuickSettings { order: base, .. } = base.as_ref() else {
                    panic!("unexpected base {base:?}");
                };
                assert_eq!(base, order);
                *order
            }
            other => panic!("unexpected {other:?}"),
        };
        for look in opentaskbar_core::settings::ChipLookFamily::QuickSettings.looks() {
            let mut settings = DockSettings::default();
            settings.set_chip_look("quicksettings", *look);
            settings.set_quick_settings_order(chosen);
            settings.set_widget_expand("quicksettings", true);
            let mut runtime = WidgetRuntime::with_settings(&settings);
            let dock = runtime.dock_chip_spec("quicksettings", &settings, true);
            assert_eq!(shown(&dock), chosen, "{look:?}");
            // The Dynamic Island and vertical docks keep the original order.
            let plain = runtime.chip_spec("quicksettings", &settings, true);
            assert_eq!(shown(&plain), QuickSettingsGroup::ALL, "{look:?}");

            runtime.expanded_chip = Some("quicksettings".into());
            let open = runtime.dock_chip_spec("quicksettings", &settings, true);
            assert_eq!(shown(&open), chosen, "{look:?}");
            let names: Vec<&str> = extension(&open)
                .expect("details")
                .iter()
                .map(|(label, _)| label.as_str())
                .collect();
            let expected = [loc::Key::NightLight, loc::Key::Bluetooth, loc::Key::WiFi].map(loc::t);
            assert_eq!(names, expected, "{look:?}");
        }
    }

    #[test]
    fn a_media_chip_without_a_session_has_no_details() {
        use opentaskbar_ui::chip_spec::{MediaChipHint, set_chip_media_hint};
        let previous = chip_media_hint();
        set_chip_media_hint(MediaChipHint::default());
        let mut settings = DockSettings::default();
        settings.set_widget_expand("media", true);
        let idle = WidgetChipSpec::Media {
            title: "Nothing playing".into(),
            artist: String::new(),
            position_text: String::new(),
            duration_text: String::new(),
            progress: 0.0,
        };
        let out = personalize("media", idle.clone(), &settings, true);
        assert_eq!(format!("{out:?}"), format!("{idle:?}"));
        assert_eq!(composed_metrics("media", &idle)[0].share, None);
        set_chip_media_hint(previous);
    }

    #[test]
    fn detail_lines_drop_placeholders_and_repeats() {
        with_playing_media(|| {
            let live = WidgetChipSpec::Media {
                title: "Radio".into(),
                artist: String::new(),
                position_text: "Live".into(),
                duration_text: String::new(),
                progress: 0.0,
            };
            let values: Vec<String> = expansion_lines(&live, Vec::new())
                .into_iter()
                .map(|(_, value)| value)
                .collect();
            assert_eq!(values, ["Radio", "Live"]);
        });
        let clock = WidgetChipSpec::Timed {
            is_focus: false,
            running: true,
            text: "04:10".into(),
        };
        let extra = vec![
            (String::new(), "3 laps".to_owned()),
            (String::new(), "3 laps".to_owned()),
            (String::new(), "—".to_owned()),
        ];
        assert_eq!(expansion_lines(&clock, extra).len(), 3);
    }

    #[test]
    fn the_runtime_expands_only_the_named_special_chip() {
        let mut settings = DockSettings::default();
        settings.set_widget_expand("stopwatch", true);
        settings.set_widget_expand("countdown", true);
        let mut runtime = WidgetRuntime::with_settings(&settings);
        runtime.expanded_chip = Some("stopwatch".into());
        let stopwatch = runtime.dock_chip_spec("stopwatch", &settings, true);
        assert!(extension(&stopwatch).is_some());
        let countdown = runtime.dock_chip_spec("countdown", &settings, true);
        assert!(extension(&countdown).is_none());
    }

    #[test]
    fn default_settings_leave_specs_unchanged() {
        let settings = DockSettings::default();
        for (id, spec) in [
            ("clock", sample_clock()),
            ("stats", sample_stats()),
            ("battery", sample_battery(true, 64, false)),
        ]
        .into_iter()
        .chain(own_chips())
        {
            let result = personalize(id, spec.clone(), &settings, false);
            assert_eq!(format!("{result:?}"), format!("{spec:?}"), "{id}");
            let expanded = personalize(id, spec.clone(), &settings, true);
            assert_eq!(
                format!("{expanded:?}"),
                format!("{spec:?}"),
                "{id} expanded"
            );
        }
    }

    #[test]
    fn layout_applies_to_clock_stats_and_battery() {
        let mut settings = DockSettings::default();
        let layout = ChipPartLayout::from_parts(
            &[ChipPart::Value, ChipPart::Graph, ChipPart::Text],
            &[ChipPart::Icon],
        )
        .expect("valid layout");
        settings.set_chip_part_layout("clock", Some(layout.clone()));
        settings.set_chip_part_layout("stats", Some(layout.clone()));
        settings.set_chip_part_layout("battery", Some(layout));

        let WidgetChipSpec::Styled {
            look,
            data: ChipLookData::Composed(clock),
            ..
        } = personalize("clock", sample_clock(), &settings, false)
        else {
            panic!("clock should be composed");
        };
        assert_eq!(look, ChipLook::Original);
        assert_eq!(
            clock.parts,
            [ChipPart::Value, ChipPart::Graph, ChipPart::Text]
        );
        assert_eq!(clock.metrics.len(), 1);
        assert_eq!(clock.metrics[0].value, "14:30");
        assert_eq!(clock.metrics[0].text, "Dec 24");
        assert_eq!(clock.details, Vec::<(String, String)>::new());

        let WidgetChipSpec::Styled {
            data: ChipLookData::Composed(stats),
            ..
        } = personalize("stats", sample_stats(), &settings, false)
        else {
            panic!("stats should be composed");
        };
        assert_eq!(stats.metrics.len(), 2);
        assert_eq!(stats.metrics[0].value, "42%");
        assert_eq!(stats.metrics[0].share, Some(420));
        assert!(stats.metrics[0].trend.len() >= 2);
        assert_eq!(stats.metrics[1].value, "71%");
        assert_eq!(stats.metrics[1].share, Some(710));

        let WidgetChipSpec::Styled {
            data: ChipLookData::Composed(battery),
            ..
        } = personalize("battery", sample_battery(true, 64, true), &settings, false)
        else {
            panic!("battery should be composed");
        };
        assert_eq!(battery.metrics.len(), 1);
        assert_eq!(battery.metrics[0].share, Some(640));
    }

    #[test]
    fn quota_bars_agree_with_the_printed_percentage() {
        let quota = |percent| WidgetChipSpec::AiDual {
            provider_id: "claude",
            brand_color: None,
            rows: vec![("5h".into(), Some(0.25), (0, 0, 0), String::new())],
            session_row: 0,
            percent,
        };
        for (mode, value, share) in [
            (telemetry::AiPercentMode::Off, "75%", 750),
            (telemetry::AiPercentMode::Remaining, "75%", 750),
            (telemetry::AiPercentMode::Used, "25%", 250),
        ] {
            let metrics = composed_metrics("aiusage_claude", &quota(mode));
            assert_eq!(metrics[0].value, value);
            assert_eq!(metrics[0].share, Some(share));
        }
        let copilot = WidgetChipSpec::AiCopilot {
            value_text: "60%".into(),
            meta_text: "Monthly".into(),
            used: Some(0.4),
            bar_color: (0, 0, 0),
        };
        let metrics = composed_metrics("aiusage_copilot", &copilot);
        assert_eq!(metrics[0].share, Some(600));
        assert_eq!(chip_reading("aiusage_copilot", &copilot).percent, Some(60));
    }

    #[test]
    fn unsupported_widgets_and_non_composable_states_stay_unchanged() {
        let mut settings = DockSettings::default();
        let layout = ChipPartLayout::from_parts(&[ChipPart::Value], &[]).expect("valid layout");
        settings.set_chip_part_layout("quicksettings", Some(layout.clone()));
        settings.set_chip_part_layout("email", Some(layout));

        for (id, spec) in own_chips() {
            if id == "quicksettings" {
                let out = personalize(id, spec.clone(), &settings, true);
                assert_eq!(format!("{out:?}"), format!("{spec:?}"), "{id}");
            }
        }

        let signed_out_email = WidgetChipSpec::Email {
            provider: EmailProvider::Gmail,
            address: String::new(),
            unread_count: None,
            signed_out: true,
            sign_in_label: "Sign in",
            settings_label: "Settings",
        };
        let out = personalize("email", signed_out_email.clone(), &settings, false);
        assert_eq!(format!("{out:?}"), format!("{signed_out_email:?}"));
    }

    #[test]
    fn expansion_requires_opt_in_and_matches_expanded_chip_id() {
        let mut settings = DockSettings::default();
        let mut runtime = WidgetRuntime::with_settings(&settings);
        runtime.expanded_chip = Some("clock".into());

        // Without opt-in, dock_chip_spec does not wrap into Composed.
        assert!(!matches!(
            runtime.dock_chip_spec("clock", &settings, true),
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(_),
                ..
            }
        ));

        settings.set_widget_expand("clock", true);
        let WidgetChipSpec::Styled {
            data: ChipLookData::Composed(expanded),
            ..
        } = runtime.dock_chip_spec("clock", &settings, true)
        else {
            panic!("expanded clock should be composed");
        };
        assert_ne!(expanded.details, Vec::<(String, String)>::new());

        // Another widget id is not expanded.
        settings.set_widget_expand("battery", true);
        assert!(!matches!(
            runtime.dock_chip_spec("battery", &settings, true),
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(_),
                ..
            }
        ));
    }

    #[test]
    fn chip_reading_covers_percentage_widgets() {
        assert_eq!(
            chip_reading("stats", &sample_stats()),
            ChipReading {
                percent: Some(71),
                active: None,
            }
        );
        assert_eq!(
            chip_reading("battery", &sample_battery(true, 45, false)),
            ChipReading {
                percent: Some(45),
                active: None,
            }
        );
        assert_eq!(
            chip_reading("battery", &sample_battery(false, 45, false)),
            ChipReading::default()
        );
        let bt = WidgetChipSpec::Bluetooth {
            appearance: WirelessBatteryAppearance::Classic,
            tier: WirelessBatterySizeTier::Compact,
            devices: vec![
                BluetoothChipDevice::simple(
                    "d1",
                    "Mouse",
                    BluetoothDeviceKind::Mouse,
                    80,
                    WirelessChipState::Normal,
                ),
                BluetoothChipDevice::simple(
                    "d2",
                    "Headset",
                    BluetoothDeviceKind::Headphones,
                    22,
                    WirelessChipState::Low,
                ),
                BluetoothChipDevice::simple(
                    "d3",
                    "Keyboard",
                    BluetoothDeviceKind::Keyboard,
                    5,
                    WirelessChipState::Disconnected,
                ),
            ],
        };
        assert_eq!(chip_reading("bluetoothbattery", &bt).percent, Some(22));
        assert_eq!(
            chip_reading(
                "audio",
                &WidgetChipSpec::Audio {
                    volume: 65,
                    muted: false
                }
            )
            .percent,
            Some(65)
        );
        assert_eq!(
            chip_reading(
                "audio",
                &WidgetChipSpec::Audio {
                    volume: 65,
                    muted: true
                }
            )
            .percent,
            Some(0)
        );
        assert_eq!(
            chip_reading(
                "brightness",
                &WidgetChipSpec::Brightness {
                    percent: Some(80),
                    monitor_count: 1,
                    linked: false,
                    show_percent: true,
                }
            )
            .percent,
            Some(80)
        );
        assert_eq!(
            chip_reading(
                "dayprogress",
                &WidgetChipSpec::DayProgress {
                    ratio: 0.376,
                    percent: "38%".into(),
                    unit: "Day".into(),
                    mode: PeriodProgressChipMode::Percent,
                }
            )
            .percent,
            Some(38)
        );
        let quota = |percent| WidgetChipSpec::AiDual {
            provider_id: "claude",
            brand_color: None,
            rows: vec![
                ("5h".into(), Some(0.25), (0, 0, 0), String::new()),
                ("7d".into(), Some(0.84), (0, 0, 0), String::new()),
            ],
            session_row: 0,
            percent,
        };
        // The window closest to its limit, in the direction the chip prints.
        let remaining = quota(telemetry::AiPercentMode::Remaining);
        assert_eq!(chip_reading("aiusage_claude", &remaining).percent, Some(16));
        let used = quota(telemetry::AiPercentMode::Used);
        assert_eq!(chip_reading("aiusage_claude", &used).percent, Some(84));
        let custom = WidgetChipSpec::Custom {
            label: "Disk".into(),
            value: "52%".into(),
            ratio: Some(0.52),
            icon: WidgetIcon::Glyph(0xE7B8),
            color: (0, 0, 0),
            details: Vec::new(),
        };
        assert_eq!(chip_reading("custom:disk", &custom).percent, Some(52));
    }

    #[test]
    fn chip_reading_covers_activity_widgets() {
        let media_playing = WidgetChipSpec::Media {
            title: "Track".into(),
            artist: String::new(),
            position_text: String::new(),
            duration_text: String::new(),
            progress: 0.0,
        };
        let media_idle = WidgetChipSpec::Media {
            title: "   ".into(),
            artist: String::new(),
            position_text: String::new(),
            duration_text: String::new(),
            progress: 0.0,
        };
        assert_eq!(chip_reading("media", &media_playing).active, Some(true));
        assert_eq!(chip_reading("media", &media_idle).active, Some(false));

        assert_eq!(
            chip_reading(
                "stopwatch",
                &WidgetChipSpec::Timed {
                    is_focus: false,
                    running: true,
                    text: "01:00".into(),
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "focus",
                &WidgetChipSpec::Timed {
                    is_focus: true,
                    running: false,
                    text: "25:00".into(),
                }
            )
            .active,
            Some(false)
        );
        assert_eq!(
            chip_reading(
                "awake",
                &WidgetChipSpec::Awake {
                    mood: CaffeineMood::ActiveTimed,
                    label: "Awake",
                    remaining: Some("30m".into()),
                    keep_display: true,
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "email",
                &WidgetChipSpec::Email {
                    provider: EmailProvider::Gmail,
                    address: "a@b.c".into(),
                    unread_count: Some(3),
                    signed_out: false,
                    sign_in_label: "Sign in",
                    settings_label: "Settings",
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "email",
                &WidgetChipSpec::Email {
                    provider: EmailProvider::Gmail,
                    address: String::new(),
                    unread_count: Some(3),
                    signed_out: true,
                    sign_in_label: "Sign in",
                    settings_label: "Settings",
                }
            )
            .active,
            None
        );
        assert_eq!(
            chip_reading(
                "todo",
                &WidgetChipSpec::Todo {
                    active_task: "Ship".into(),
                    remaining_label: "1 left".into(),
                    has_remaining: true,
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "filedrop",
                &WidgetChipSpec::FileDrop {
                    count_label: "2 files".into(),
                    types_summary: "PDF · PNG".into(),
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "filedrop",
                &WidgetChipSpec::FileDrop {
                    count_label: loc::t(loc::Key::FileDropEmpty).to_owned(),
                    types_summary: String::new(),
                }
            )
            .active,
            Some(false)
        );
        assert_eq!(
            chip_reading(
                "filedrop",
                &WidgetChipSpec::FileDrop {
                    count_label: "Data error".into(),
                    types_summary: String::new(),
                }
            )
            .active,
            None
        );
        assert_eq!(
            chip_reading(
                "twitch",
                &WidgetChipSpec::Twitch {
                    live_count: 1,
                    configured: true,
                    label: "1 live".into(),
                    live: None,
                }
            )
            .active,
            Some(true)
        );
        assert_eq!(
            chip_reading(
                "kick",
                &WidgetChipSpec::Kick {
                    live_count: 0,
                    configured: true,
                    channel_count: 1,
                    primary_viewers: 0,
                    primary_followers: None,
                    live: None,
                }
            )
            .active,
            Some(false)
        );
    }
}
