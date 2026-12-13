// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]
use crate::dock::dcomp::*;
use crate::dock::dynamic_island::{AnalyticsAtmosphereKind, DevAtmosphereKind, SurfaceAtmosphere};
use crate::widgets::{
    STOPWATCH_TEXT_GAP_DIPS, STOPWATCH_TEXT_LEFT_DIPS, TIMED_CHIP_BUTTON_INSET_DIPS,
    TIMED_CHIP_BUTTON_MAX_DIPS, stats_column_layout, stats_row_layout, weather_show_range,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};

/// Brand color for Developer & Analytics marks on Dock chrome (`dock-chips-v4.html`).
fn island_dev_brand_color(icon: crate::widgets::IslandDevIcon, pal: &design::Palette) -> Rgb {
    use crate::widgets::IslandDevIcon as Icon;
    match icon {
        Icon::Star => (0xe3, 0xa3, 0x36),
        Icon::GitBranch => (0xf0, 0x50, 0x32),
        Icon::Linear => (0x5e, 0x6a, 0xd2),
        Icon::Supabase => (0x3e, 0xcf, 0x8e),
        Icon::LeetCode => (0xff, 0xa1, 0x16),
        Icon::Plausible => (0x58, 0x50, 0xec),
        Icon::DataFast => (0x3b, 0x82, 0xf6),
        Icon::Resend | Icon::Dub => pal.text_primary,
        Icon::GitHub | Icon::PullRequest | Icon::Issue => pal.text_secondary,
    }
}

/// Native Direct2D vector path for Developer & Analytics Dynamic Island marks.
pub(crate) fn island_dev_icon_path(icon: crate::widgets::IslandDevIcon) -> &'static str {
    use crate::widgets::IslandDevIcon as Icon;
    match icon {
        Icon::GitHub => design::brand_paths::brand_path_data("dev_github_notifications")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::PullRequest => design::brand_paths::GITHUB_PR_PATH,
        Icon::Issue => design::brand_paths::GITHUB_ISSUE_PATH,
        Icon::Star => design::brand_paths::GITHUB_STAR_PATH,
        Icon::GitBranch => design::brand_paths::GIT_BRANCH_PATH,
        Icon::Linear => design::brand_paths::brand_path_data("dev_linear")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::Supabase => design::brand_paths::brand_path_data("dev_supabase")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::Resend => design::brand_paths::brand_path_data("dev_resend")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::LeetCode => design::brand_paths::brand_path_data("dev_leetcode")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::Plausible => design::brand_paths::brand_path_data("dev_plausible")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::DataFast => design::brand_paths::brand_path_data("dev_datafast")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
        Icon::Dub => design::brand_paths::brand_path_data("dev_dub")
            .unwrap_or(design::brand_paths::GITHUB_PR_PATH),
    }
}

/// Splits a formatted clock string (`"14:12"`, `"2:05 PM"`) into two-digit `(hours, minutes)`.
fn split_flip_clock_digits(time: &str) -> (String, String) {
    let core = time.split_whitespace().next().unwrap_or(time).trim();
    let (h, m) = core.split_once(':').unwrap_or(("00", "00"));
    let h_digits: String = h.chars().filter(char::is_ascii_digit).collect();
    let m_digits: String = m.chars().filter(char::is_ascii_digit).collect();
    let hh = match h_digits.len() {
        0 => "00".to_owned(),
        1 => format!("0{h_digits}"),
        _ => h_digits[h_digits.len() - 2..].to_owned(),
    };
    let mm = match m_digits.len() {
        0 => "00".to_owned(),
        1 => format!("0{m_digits}"),
        _ => m_digits[..2].to_owned(),
    };
    (hh, mm)
}

#[derive(Clone, Copy)]
enum FinanceLogoKind<'a> {
    Crypto(&'a str, Option<&'a WidgetIcon>),
    Stock(&'a str, Option<&'a WidgetIcon>),
    Currency(&'a str),
}

const VERTICAL_WIDGET_ICON_CENTER_X_OFFSET_DIPS: f32 = -1.0;
const VERTICAL_WIDGET_ICON_CENTER_Y_DIPS: f32 = 16.0;

struct IslandQuotePill<'a> {
    ticker: &'a str,
    value: &'a str,
    delta: Option<&'a str>,
    icon: Option<&'a WidgetIcon>,
    color: Option<Rgb>,
    stale: bool,
}

fn quote_pill(spec: &WidgetChipSpec) -> Option<IslandQuotePill<'_>> {
    use design::brand_paths::{crypto_brand_color, stock_brand_color};
    match spec {
        WidgetChipSpec::Crypto {
            icon,
            symbol,
            price,
            change,
            stale,
            status,
            ..
        }
        | WidgetChipSpec::StockMarket {
            icon,
            symbol,
            price,
            change,
            stale,
            status,
            ..
        } => Some(IslandQuotePill {
            ticker: symbol,
            value: price.as_deref().unwrap_or(status),
            delta: change.as_deref(),
            icon: Some(icon),
            color: if matches!(spec, WidgetChipSpec::Crypto { .. }) {
                crypto_brand_color(symbol)
            } else if symbol == "AAPL" {
                None
            } else {
                stock_brand_color(symbol)
            },
            stale: *stale,
        }),
        WidgetChipSpec::Currency {
            pair,
            rate,
            stale,
            status,
            ..
        } => Some(IslandQuotePill {
            ticker: pair,
            value: rate.as_deref().unwrap_or(status),
            delta: None,
            icon: None,
            color: None,
            stale: *stale,
        }),
        _ => None,
    }
}

fn vertical_primary_font_size(id: &str) -> f32 {
    if id == "crypto" { 9.0 } else { 12.0 }
}

fn vertical_widget_icon(id: &str) -> Option<WidgetIcon> {
    let (name, scale, style) = match id {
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

fn vertical_widget_summary(
    id: &str,
    spec: &WidgetChipSpec,
    is_dark: bool,
) -> (WidgetIcon, Rgb, String, String, Option<f32>) {
    let pal = design::palette(is_dark);
    let default_icon = match id {
        "clock" => WidgetIcon::Glyph(0xE823),
        "worldclock" => WidgetIcon::Glyph(0xE774),
        "weather" => WidgetIcon::Glyph(0xE753),
        "currency" => WidgetIcon::Glyph(0xE8D4),
        "crypto" => WidgetIcon::Glyph(0xE945),
        "stockmarket" => WidgetIcon::Glyph(0xE9D9),
        "prayer" => WidgetIcon::Glyph(0xE708),
        "dayprogress" => WidgetIcon::Glyph(0xE916),
        "stopwatch" => WidgetIcon::Glyph(0xE916),
        "countdown" => WidgetIcon::Glyph(0xE823),
        "focus" => WidgetIcon::Glyph(0xE7C1),
        "stats" => WidgetIcon::Glyph(0xE9D9),
        "netspeed" => WidgetIcon::Glyph(0xE968),
        "battery" => WidgetIcon::Glyph(0xE850),
        "bluetoothbattery" => WidgetIcon::Glyph(0xE702),
        "storage" => WidgetIcon::Glyph(0xE7B8),
        "media" => WidgetIcon::Glyph(0xE768),
        "audio" => WidgetIcon::Glyph(0xE767),
        "brightness" => WidgetIcon::Glyph(0xE706),
        "quicksettings" => WidgetIcon::Glyph(0xE713),
        "quicknotes" => WidgetIcon::Glyph(0xE70B),
        "todo" => WidgetIcon::Glyph(0xE8FB),
        "filedrop" | "stacks" => WidgetIcon::Glyph(0xE8B7),
        "clipboardhistory" => WidgetIcon::Glyph(0xE8C8),
        "gitstatus" => WidgetIcon::Glyph(0xE756),
        "githubactivity" => WidgetIcon::Glyph(0xE77B),
        "email" => WidgetIcon::Glyph(0xE7F4),
        "screenshot" => WidgetIcon::Glyph(0xE7C3),
        "groups" => WidgetIcon::Glyph(0xF0E2),
        "keyboard" => WidgetIcon::Glyph(0xE765),
        "dev_plausible" => WidgetIcon::Glyph(0xE9D2),
        "dev_datafast" => WidgetIcon::Glyph(0xE9F9),
        "dev_dub" => WidgetIcon::Glyph(0xE71B),
        "social_youtube" => WidgetIcon::Glyph(0xE714),
        _ => WidgetIcon::Glyph(0xE8A5),
    };
    let (icon, mut color) = match spec {
        WidgetChipSpec::Crypto { icon, .. }
        | WidgetChipSpec::StockMarket { icon, .. }
        | WidgetChipSpec::Simple { icon, .. }
        | WidgetChipSpec::Custom { icon, .. }
        | WidgetChipSpec::Icon { icon, .. } => {
            let color = match spec {
                WidgetChipSpec::Crypto { .. } | WidgetChipSpec::StockMarket { .. } => {
                    pal.widget_accent
                }
                WidgetChipSpec::Simple { icon_color, .. }
                | WidgetChipSpec::Icon { icon_color, .. } => *icon_color,
                WidgetChipSpec::Custom { color, .. } => *color,
                _ => pal.widget_accent,
            };
            (icon.clone(), color)
        }
        WidgetChipSpec::Weather { icon_color, .. } => (default_icon.clone(), *icon_color),
        _ => (default_icon.clone(), pal.widget_accent),
    };
    let icon = if let Some(icon) = vertical_widget_icon(id) {
        color = pal.text_primary;
        icon
    } else {
        icon
    };
    let unavailable = || loc::t("SystemDataUnavailable").clone();
    let (primary, secondary, ratio) = match spec {
        WidgetChipSpec::Clock { time, date, .. } => (time.clone(), date.clone(), None),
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
            (
                primary.clone(),
                if *icon_only {
                    String::new()
                } else {
                    secondary.clone()
                },
                None,
            )
        }
        WidgetChipSpec::Currency { rate, status, .. } => (
            rate.clone().unwrap_or_else(|| status.clone()),
            String::new(),
            None,
        ),
        WidgetChipSpec::Crypto { price, status, .. } => (
            price.clone().unwrap_or_else(|| status.clone()),
            String::new(),
            None,
        ),
        WidgetChipSpec::StockMarket {
            price,
            freshness,
            status,
            ..
        } => (
            price.clone().unwrap_or_else(|| status.clone()),
            freshness.clone().unwrap_or_default(),
            None,
        ),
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
                (
                    next_time.clone(),
                    countdown.clone().unwrap_or_else(|| next_name.clone()),
                    None,
                )
            } else {
                (
                    status.clone().unwrap_or_else(unavailable),
                    city.clone(),
                    None,
                )
            }
        }
        WidgetChipSpec::DayProgress {
            ratio,
            percent,
            unit,
        } => (percent.clone(), unit.clone(), Some(*ratio)),
        WidgetChipSpec::Timed {
            is_focus,
            running,
            text,
        } => (
            text.clone(),
            if *running {
                loc::t("WidgetDetailRunning").clone()
            } else if *is_focus {
                loc::t("WidgetDetailPaused").clone()
            } else {
                String::new()
            },
            None,
        ),
        WidgetChipSpec::SystemStats { columns } => columns.first().map_or_else(
            || (unavailable(), String::new(), None),
            |column| {
                (
                    column.value_text.clone(),
                    column.label.clone(),
                    Some(column.ratio),
                )
            },
        ),
        WidgetChipSpec::NetSpeed { down, up, .. } => (down.clone(), up.clone(), None),
        WidgetChipSpec::BatteryLiquid {
            present,
            percent,
            charging,
            ..
        } => (
            if *present {
                crate::widgets::format_percent(*percent)
            } else {
                loc::t("WidgetDetailNoBattery").clone()
            },
            if *charging {
                loc::t("Charging").clone()
            } else {
                String::new()
            },
            (*present).then_some(*percent as f32 / 100.0),
        ),
        WidgetChipSpec::Bluetooth { devices } => devices.first().map_or_else(
            || (unavailable(), String::new(), None),
            |(kind, percent, _, _)| {
                (
                    crate::widgets::format_percent(*percent),
                    crate::widgets::telemetry::bluetooth_kind_label(*kind).clone(),
                    Some(*percent as f32 / 100.0),
                )
            },
        ),
        WidgetChipSpec::Storage { drives } => drives.first().map_or_else(
            || (unavailable(), String::new(), None),
            |(drive, usage)| (usage.clone(), drive.clone(), None),
        ),
        WidgetChipSpec::Media {
            title,
            artist,
            position_text,
            duration_text,
            progress,
        } => (
            title.clone(),
            if !artist.trim().is_empty() {
                artist.clone()
            } else if !position_text.is_empty() {
                format!("{position_text} / {duration_text}")
            } else {
                String::new()
            },
            Some(*progress),
        ),
        WidgetChipSpec::Audio { volume, muted } => (
            crate::widgets::format_percent(*volume),
            if *muted {
                loc::t("WidgetDetailMuted").clone()
            } else {
                String::new()
            },
            Some(*volume as f32 / 100.0),
        ),
        WidgetChipSpec::QuickSettings { .. } => spec.details_lines().first().map_or_else(
            || (unavailable(), String::new(), None),
            |(label, value)| (value.clone(), label.clone(), None),
        ),
        WidgetChipSpec::Screenshot { .. } => (loc::t("WidgetScreenshot"), String::new(), None),
        WidgetChipSpec::AiDual { .. }
        | WidgetChipSpec::AiOpenCode { .. }
        | WidgetChipSpec::AiCopilot { .. }
        | WidgetChipSpec::AiBalance { .. } => spec.details_lines().first().map_or_else(
            || (unavailable(), String::new(), None),
            |(label, value)| (value.clone(), label.clone(), None),
        ),
        WidgetChipSpec::Simple { top, bottom, .. } => (top.clone(), bottom.clone(), None),
        WidgetChipSpec::Keyboard { code, display_name } => {
            (code.clone(), display_name.clone(), None)
        }
        WidgetChipSpec::Email {
            address,
            unread_count,
            signed_out,
            sign_in_label,
            ..
        } => {
            if *signed_out {
                (sign_in_label.clone(), String::new(), None)
            } else {
                (address.clone(), email_count_label(*unread_count), None)
            }
        }
        WidgetChipSpec::Todo {
            active_task,
            remaining_label,
            has_remaining,
        } => (
            active_task.clone(),
            if !*has_remaining {
                String::new()
            } else {
                remaining_label.clone()
            },
            None,
        ),
        WidgetChipSpec::FileDrop {
            count_label,
            types_summary,
        } => (count_label.clone(), types_summary.clone(), None),
        WidgetChipSpec::Icon { .. } => (String::new(), String::new(), None),
        WidgetChipSpec::IslandProductivity(chip) => {
            let (primary, secondary) = chip.summary();
            (primary, secondary, None)
        }
        WidgetChipSpec::Custom {
            label,
            value,
            ratio,
            ..
        } => (value.clone(), label.clone(), *ratio),
        WidgetChipSpec::Analytics {
            label, value_text, ..
        } => (value_text.clone(), label.clone(), None),
        WidgetChipSpec::Brightness { percent, .. } => {
            let text = percent.map_or_else(unavailable, |p| {
                crate::widgets::format_percent(u32::from(p))
            });
            let ratio = percent.map(|p| f32::from(p) / 100.0);
            (text, loc::t("WidgetBrightness"), ratio)
        }
        WidgetChipSpec::WorldClock { code, time, .. } => (time.clone(), code.clone(), None),
        WidgetChipSpec::Social {
            label,
            playback,
            ambient: Some(_),
            ..
        } => (
            label.clone(),
            playback
                .as_ref()
                .map_or_else(String::new, |p| p.elapsed.clone()),
            playback
                .as_ref()
                .map(|p| f32::from(p.ratio_permille) / 1000.0),
        ),
        WidgetChipSpec::Social {
            label, value_text, ..
        } => (value_text.clone(), label.clone(), None),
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
            (value, handle.clone(), None)
        }
        WidgetChipSpec::Awake {
            label, remaining, ..
        } => match remaining {
            Some(rem) => (rem.clone(), label.clone(), None),
            None => (label.clone(), String::new(), None),
        },
        WidgetChipSpec::GitHubPrIssues { prs, issues, .. } => (prs.clone(), issues.clone(), None),
        WidgetChipSpec::GitHubStars { stars, delta, .. } => {
            (stars.clone(), delta.clone().unwrap_or_default(), None)
        }
        WidgetChipSpec::Heatmap { summary_lines, .. } => summary_lines.first().map_or_else(
            || (unavailable(), String::new(), None),
            |(label, value)| (value.clone(), label.clone(), None),
        ),
        WidgetChipSpec::IslandDevPill {
            primary, secondary, ..
        } => (primary.clone(), secondary.clone().unwrap_or_default(), None),
        WidgetChipSpec::Markets {
            available,
            symbol,
            price,
            delta,
            status,
            ..
        } => {
            if *available {
                (price.clone(), format!("{symbol} {delta}"), None)
            } else {
                (
                    status.clone().unwrap_or_else(unavailable),
                    symbol.clone(),
                    None,
                )
            }
        }
        WidgetChipSpec::Calendar {
            primary, secondary, ..
        } => (primary.clone(), secondary.clone(), None),
        WidgetChipSpec::Twitch {
            live: Some(pill), ..
        }
        | WidgetChipSpec::Kick {
            live: Some(pill), ..
        } => (pill.channel.clone(), pill.viewers.clone(), None),
        WidgetChipSpec::Kick {
            live_count,
            configured,
            channel_count,
            primary_viewers,
            primary_followers,
            ..
        } => (
            crate::widgets::kick_chip_label(
                *configured,
                *live_count,
                *channel_count,
                *primary_viewers,
                *primary_followers,
            ),
            loc::t("WidgetKick"),
            None,
        ),
        WidgetChipSpec::Twitch { label, .. } => (label.clone(), loc::t("WidgetTwitch"), None),
    };
    (icon, color, primary, secondary, ratio)
}

const ISLAND_CLOCK_CONTENT_LEFT: f32 = 26.0;
const ISLAND_CLOCK_COLUMN_GAP: f32 = 10.0;
const ISLAND_CLOCK_RIGHT_PAD: f32 = 6.0;

fn island_clock_date_label(date: &str, weekday: &str) -> String {
    if date.is_empty()
        || weekday.is_empty()
        || crate::widgets::clock_weekday_is_redundant(date, weekday)
    {
        date.to_owned()
    } else {
        loc::t_fmt_culture(loc::language(), "CalendarFullDateFormat", &[weekday, date])
    }
}

fn stable_clock_time(time: &str) -> String {
    time.chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect()
}

const DOCK_CLOCK_RIGHT_PAD: f32 = 8.0;

fn todo_badge_bounds(width: f32, has_remaining: bool, label_width: f32) -> Option<(f32, f32)> {
    let right = width - 10.0;
    let left = right - (label_width + 14.0).max(42.0);
    // Leave at least 40 DIPs for the title after the checkbox and before the gap.
    (has_remaining && left >= 30.0 + 40.0 + 8.0).then_some((left, right))
}

fn dock_clock_beside_columns(first_width: f32) -> (f32, f32, f32) {
    let first_right = 28.0 + first_width + 2.0;
    let divider = first_right + 5.0;
    (first_right, divider, divider + 7.0)
}

fn dock_clock_beside_min_width(time_w: f32, date_w: f32) -> f32 {
    let (_, _, date_left) = dock_clock_beside_columns(time_w.max(40.0));
    (date_left + date_w + DOCK_CLOCK_RIGHT_PAD + 2.0).max(126.0)
}

fn clock_stacked_date_label(date: &str, weekday: &str) -> String {
    if crate::widgets::clock_weekday_is_redundant(date, weekday) {
        date.to_owned()
    } else {
        format!("{date} · {weekday}")
    }
}

fn island_clock_row_width(time_w: f32, date_w: f32) -> f32 {
    let date_column = if date_w > 0.0 {
        ISLAND_CLOCK_COLUMN_GAP + date_w
    } else {
        0.0
    };
    ISLAND_CLOCK_CONTENT_LEFT + time_w + date_column + ISLAND_CLOCK_RIGHT_PAD + 2.0
}

/// Additional chip data normally supplied by the dock's live caches.
pub(crate) enum ChipPaintData {
    Live,
    Media(crate::widgets::MediaChipHint),
    Storage(HashMap<String, f32>),
}

type ChipTarget<R> =
    fn(&DcompEngine, u32, u32, &mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>) -> Result<R>;

impl DcompEngine {
    fn draw_chip_to<R>(
        &self,
        target: ChipTarget<R>,
        width: u32,
        height: u32,
        mut paint: impl FnMut(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<R> {
        target(self, width, height, &mut paint)
    }

    /// The same tabular DirectWrite metrics are used for chip sizing and drawing.
    pub(crate) fn measure_chip_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        height: f32,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let wtxt: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the factory and typography are live COM objects owned by this engine.
        unsafe {
            if let Ok(layout) =
                self.dwrite_factory
                    .CreateTextLayout(&wtxt, fmt, 400.0, height.max(16.0))
            {
                let _ = layout.SetTypography(
                    &self.tnum_typo,
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wtxt.len() as u32,
                    },
                );
                let mut metrics = DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    return metrics.widthIncludingTrailingWhitespace.ceil();
                }
            }
        }
        text.chars().count() as f32 * 7.5
    }

    /// Keep at least enough width for the fonts and columns used by the dock clock.
    pub(crate) fn dock_clock_min_width(&self, spec: &WidgetChipSpec) -> Option<f32> {
        let WidgetChipSpec::Clock {
            layout,
            time,
            date,
            weekday,
            ..
        } = spec
        else {
            return None;
        };
        let measure = |text: &str, size: f32, bold: bool| {
            let fmt = self.cached_text_format(size, bold, 1).ok()?;
            Some(self.measure_chip_text(text, &fmt, 38.0))
        };
        let steady_time = stable_clock_time(time);
        if date.is_empty() {
            let time_w = measure(&steady_time, design::fonts::scaled_size(15.0), true)?;
            return Some(34.0 + time_w);
        }
        if *layout == opentaskbar_core::settings::ClockDateLayout::Below {
            let label = clock_stacked_date_label(date, weekday);
            let time_w = measure(
                &steady_time,
                design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
                true,
            )?;
            let date_w = measure(&label, design::fonts::scaled_size(10.0), false)?;
            return Some((39.0 + time_w.max(date_w)).max(106.0));
        }
        let time_w = measure(
            &steady_time,
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
            true,
        )?;
        let date_w = measure(date, design::fonts::scaled_size(12.0), true)?;
        let weekday_w = if crate::widgets::clock_weekday_is_redundant(date, weekday) {
            0.0
        } else {
            measure(weekday, design::fonts::scaled_size(10.0), false)?
        };
        Some(dock_clock_beside_min_width(time_w, date_w.max(weekday_w)))
    }

    pub(crate) fn dock_weather_width(&self, spec: &WidgetChipSpec, base_width: f32) -> f32 {
        crate::widgets::registry::weather_width_for_content(spec, base_width, |text, size, bold| {
            self.cached_text_format(size, bold, 1)
                .map_or(0.0, |fmt| self.measure_chip_text(text, &fmt, 38.0))
        })
    }

    pub(crate) fn compact_island_chip_width(&self, spec: &WidgetChipSpec) -> Option<f32> {
        let measure = |text: &str, size: f32, bold: bool| {
            let fmt = self
                .cached_text_format(design::fonts::scaled_size(size), bold, 1)
                .ok()?;
            Some(self.measure_chip_text(text, &fmt, 38.0))
        };
        if let Some(pill) = quote_pill(spec) {
            let delta_width = pill
                .delta
                .map_or(Some(0.0), |d| measure(d, 11.0, true).map(|w| w + 12.0))?;
            return Some(
                52.0 + measure(pill.ticker, 13.0, true)?
                    + measure(pill.value, 12.0, true)?
                    + delta_width,
            );
        }
        match spec {
            WidgetChipSpec::Clock {
                layout,
                time,
                date,
                weekday,
                ..
            } => {
                let steady_time = stable_clock_time(time);
                if *layout == opentaskbar_core::settings::ClockDateLayout::Below && !date.is_empty()
                {
                    let label = clock_stacked_date_label(date, weekday);
                    let fmt = self
                        .cached_text_format(
                            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
                            true,
                            1,
                        )
                        .ok()?;
                    let time_w = self.measure_chip_text(&steady_time, &fmt, 38.0);
                    return Some((37.0 + time_w.max(measure(&label, 10.0, false)?)).max(106.0));
                }
                let date_label = island_clock_date_label(date, weekday);
                let time_size = if date.is_empty() { 15.0 } else { 14.0 };
                let time_w = measure(&steady_time, time_size, true)?;
                let date_w = measure(&date_label, 12.0, false)?;
                Some(island_clock_row_width(time_w, date_w))
            }
            WidgetChipSpec::DayProgress { percent, unit, .. } => {
                let percent_w = measure(percent, 12.0, true)?.max(measure("100%", 12.0, true)?);
                Some(44.0 + percent_w.max(measure(unit, 10.0, false)?))
            }
            _ => None,
        }
    }

    /// Renders the narrow portrait card used by the left and right dock strips.
    #[allow(clippy::too_many_arguments)]
    pub fn create_vertical_widget_chip_surface(
        &self,
        id: &str,
        spec: &WidgetChipSpec,
        settings: &opentaskbar_core::settings::DockSettings,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_rgb: Option<Rgb>,
        border_width_dips: f32,
        chrome: ChipChrome,
    ) -> Result<IDCompositionSurface> {
        let (default_icon, color, primary, secondary, ratio) =
            vertical_widget_summary(id, spec, is_dark);
        let has_figma_vertical_icon = matches!(&default_icon, WidgetIcon::Lucide { .. });
        let icon = crate::widgets::widget_icons::resolve_widget_icon(id, settings, default_icon);
        let w_px = (width_dips * dpi).ceil().max(1.0) as u32;
        let h_px = (height_dips * dpi).ceil().max(1.0) as u32;
        let card_style = ChipCardStyle::resolve_vertical(chrome);
        let primary_format = self.cached_text_format(
            design::fonts::scaled_size(vertical_primary_font_size(id)),
            true,
            0,
        )?;
        let secondary_format =
            self.cached_text_format(design::fonts::scaled_size(9.0), false, 0)?;
        let palette = design::palette(is_dark);
        let live = crate::widgets::LivePlatform::from_widget_id(id);
        let text_primary = color_rgba(
            palette.text_primary.0,
            palette.text_primary.1,
            palette.text_primary.2,
            1.0,
        );
        let text_secondary = color_rgba(
            palette.text_secondary.0,
            palette.text_secondary.1,
            palette.text_secondary.2,
            1.0,
        );
        let (text_primary, text_secondary) = if live.is_some() && spec.live_ambient().is_some() {
            let (r, g, b) = crate::platform::win32::forced_window_colors()
                .map_or_else(|| SurfaceAtmosphere::ink(is_dark), |(ink, _)| ink);
            let ink = color_rgba(r, g, b, 1.0);
            (ink, ink)
        } else {
            (text_primary, text_secondary)
        };
        let icon_center_x = if has_figma_vertical_icon {
            width_dips * 0.5 + VERTICAL_WIDGET_ICON_CENTER_X_OFFSET_DIPS
        } else {
            width_dips * 0.5
        };
        let icon_center_y = if has_figma_vertical_icon {
            VERTICAL_WIDGET_ICON_CENTER_Y_DIPS
        } else {
            17.0
        };

        self.draw_surface(w_px, h_px, |dc, _, _| unsafe {
            let _prev = set_dpi_transform(dc, dpi);
            if spec.live_ambient().is_some() {
                draw_live_backdrop(
                    dc,
                    (width_dips, height_dips),
                    card_style.radius(height_dips),
                    is_dark,
                    interaction,
                    (border_rgb, border_width_dips),
                )?;
            } else {
                draw_chip_card(
                    &card_style,
                    dc,
                    width_dips,
                    height_dips,
                    is_dark,
                    None,
                    interaction,
                    border_rgb,
                    border_width_dips,
                )?;
            }
            let icon_size = 15.0_f32.min(width_dips * 0.5);
            if let Some(platform) = live {
                let brand = crate::platform::win32::forced_window_colors().map_or_else(
                    || {
                        crate::widgets::live_wash(platform, spec.live_ambient().is_some(), is_dark)
                            .accent
                    },
                    |(ink, _)| ink,
                );
                design::brand_paths::draw_brand_logo(
                    &self.d2d_factory,
                    dc,
                    platform.brand_id(),
                    rect(icon_center_x - 8.0, 6.0, icon_center_x + 8.0, 22.0),
                    brand,
                    1.0,
                )?;
            } else {
                draw_chip_icon(
                    self,
                    &self.d2d_factory,
                    dc,
                    &icon,
                    icon_center_x,
                    icon_center_y,
                    icon_size,
                    color,
                )?;
            }
            let primary_brush = dc.CreateSolidColorBrush(&text_primary, None)?;
            let secondary_brush = dc.CreateSolidColorBrush(&text_secondary, None)?;
            let draw_line = |text: &str,
                             format: &IDWriteTextFormat,
                             brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
                             top: f32,
                             bottom: f32| {
                if text.is_empty() {
                    return;
                }
                let utf16: Vec<u16> = text.encode_utf16().collect();
                let line_height = (bottom - top).max(1.0);
                if let Ok(layout) = self.dwrite_factory.CreateTextLayout(
                    &utf16,
                    format,
                    (width_dips - 2.0).max(1.0),
                    line_height,
                ) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    if let Ok(sign) = self.dwrite_factory.CreateEllipsisTrimmingSign(format) {
                        let _ = layout.SetTrimming(&trimming, Some(&sign));
                    }
                    dc.DrawTextLayout(
                        Vector2 { X: 0.0, Y: top },
                        &layout,
                        brush,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            };
            if secondary.is_empty() {
                draw_line(&primary, &primary_format, &primary_brush, 33.0, 47.0);
            } else {
                draw_line(&primary, &primary_format, &primary_brush, 28.0, 44.0);
                draw_line(&secondary, &secondary_format, &secondary_brush, 44.0, 56.0);
            }
            if let Some(ratio) = ratio {
                let track = dc.CreateSolidColorBrush(
                    &color_rgba(
                        palette.text_secondary.0,
                        palette.text_secondary.1,
                        palette.text_secondary.2,
                        0.2,
                    ),
                    None,
                )?;
                dc.FillRoundedRectangle(
                    &rrect(
                        5.0,
                        height_dips - 3.0,
                        width_dips - 5.0,
                        height_dips - 1.0,
                        1.0,
                    ),
                    &track,
                );
                let fill =
                    dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, 0.95), None)?;
                let available = (width_dips - 10.0).max(0.0);
                let end = 5.0 + available * ratio.clamp(0.0, 1.0);
                if end > 5.0 {
                    dc.FillRoundedRectangle(
                        &rrect(5.0, height_dips - 3.0, end, height_dips - 1.0, 1.0),
                        &fill,
                    );
                }
            }
            Ok(())
        })
    }

    /// Renders one of the 1-to-1 reference dock widget modules at automatic `height_dips`
    /// derived from the live dock pill height, using Slate/Aurora tokens and Windows 11 Fluent icons.
    #[allow(clippy::too_many_arguments)]
    pub fn create_widget_chip_surface(
        &self,
        spec: &WidgetChipSpec,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_rgb: Option<Rgb>,
        border_width_dips: f32,
        chrome: ChipChrome,
    ) -> Result<IDCompositionSurface> {
        self.create_widget_chip_surface_with_chrome(
            spec,
            width_dips,
            height_dips,
            dpi,
            is_dark,
            interaction,
            border_rgb,
            border_width_dips,
            chrome,
        )
    }

    /// `create_widget_chip_surface` with an explicit chrome (`ChipChrome::Bare` for the
    /// Dynamic Island, where chips sit directly inside the capsule).
    #[allow(clippy::too_many_arguments)]
    pub fn create_widget_chip_surface_with_chrome(
        &self,
        spec: &WidgetChipSpec,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_rgb: Option<Rgb>,
        border_width_dips: f32,
        chrome: ChipChrome,
    ) -> Result<IDCompositionSurface> {
        self.paint_widget_chip_surface(
            spec,
            width_dips,
            height_dips,
            dpi,
            is_dark,
            interaction,
            border_rgb,
            border_width_dips,
            chrome,
            &ChipPaintData::Live,
            |engine, w, h, paint| engine.draw_surface(w, h, |dc, _, _| paint(dc)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_widget_chip_surface<R>(
        &self,
        spec: &WidgetChipSpec,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_rgb: Option<Rgb>,
        border_width_dips: f32,
        chrome: ChipChrome,
        data: &ChipPaintData,
        target: ChipTarget<R>,
    ) -> Result<R> {
        let pal = design::active_palette_with_border(is_dark, border_rgb);
        let card_style = ChipCardStyle::resolve(chrome);
        // A frameless island chip never paints the per-widget card border.
        let border_rgb = if chrome == ChipChrome::Bare {
            None
        } else {
            border_rgb
        };
        let w_px = (width_dips * dpi).ceil().max(1.0) as u32;
        let h_px = (height_dips * dpi).ceil().max(1.0) as u32;
        let live_active = spec.live_ambient().is_some();
        let sky = if live_active { None } else { spec.atmosphere() };
        let has_sky_chrome = matches!(
            spec,
            WidgetChipSpec::Prayer { .. }
                | WidgetChipSpec::Clock { .. }
                | WidgetChipSpec::Weather { .. }
                | WidgetChipSpec::Calendar { .. }
                | WidgetChipSpec::Kick { .. }
                | WidgetChipSpec::Twitch { .. }
        );
        let system_colors = (has_sky_chrome || live_active)
            .then(crate::platform::win32::forced_window_colors)
            .flatten();
        let forced_colors = system_colors.is_some();
        let dark_sky = is_dark || card_style.surface.background == SurfaceBackground::TrueBlack;
        let atmosphere = sky
            .filter(|scene| {
                chrome != ChipChrome::Bare
                    && !forced_colors
                    && (matches!(scene, SurfaceAtmosphere::Prayer(_))
                        || card_style.surface.background != SurfaceBackground::None)
            })
            .map(|scene| (scene, scene.palette(dark_sky)));
        let surface_ink = system_colors
            .map(|(ink, _)| ink)
            .or_else(|| atmosphere.map(|_| SurfaceAtmosphere::ink(dark_sky)));
        let fg_p = color_rgba(
            pal.text_primary.0,
            pal.text_primary.1,
            pal.text_primary.2,
            0.98,
        );
        let fg_s = color_rgba(
            pal.text_secondary.0,
            pal.text_secondary.1,
            pal.text_secondary.2,
            0.90,
        );
        let opaque_ink = surface_ink.map(|(r, g, b)| color_rgba(r, g, b, 1.0));
        let fg_p = opaque_ink.unwrap_or(fg_p);
        let fg_s = opaque_ink.unwrap_or(fg_s);
        let track_c = if is_dark {
            color_rgba(0xff, 0xff, 0xff, 0.14)
        } else {
            color_rgba(0x18, 0x18, 0x1b, 0.14)
        };

        // Integer typography scale (`9, 10, 11, 12, 13, 15, 16, 18` DIP) for sharp pixel hinting.
        // Names are the real scaled size; legacy 12.5/11.5/10.5/9.5 aliases were removed.
        // Formats come from the engine cache; a redraw only AddRefs them.
        let fmt_18_b_l = self.cached_text_format(design::fonts::scaled_size(18.0), true, 1)?;
        let fmt_15_b_l = self.cached_text_format(design::fonts::scaled_size(15.0), true, 1)?;
        let fmt_14_b_c = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
            true,
            0,
        )?;
        let fmt_14_b_l = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
            true,
            1,
        )?;
        let fmt_13_b_c = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipPrimary),
            true,
            0,
        )?;
        let fmt_13_b_l = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipPrimary),
            true,
            1,
        )?;
        let fmt_12_b_l = self.cached_text_format(design::fonts::scaled_size(12.0), true, 1)?;
        let fmt_12_l = self.cached_text_format(design::fonts::scaled_size(12.0), false, 1)?;
        let fmt_11_b_l = self.cached_text_format(design::fonts::scaled_size(11.0), true, 1)?;
        let fmt_11_b_c = self.cached_text_format(design::fonts::scaled_size(11.0), true, 0)?;
        let fmt_11_l = self.cached_text_format(
            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipSecondary),
            false,
            1,
        )?;
        let fmt_11_b_r = self.cached_text_format(design::fonts::scaled_size(11.0), true, 2)?;
        let fmt_10_b_l = self.cached_text_format(design::fonts::scaled_size(10.0), true, 1)?;
        let fmt_10_l = self.cached_text_format(design::fonts::scaled_size(10.0), false, 1)?;
        let fmt_10_r = self.cached_text_format(design::fonts::scaled_size(10.0), false, 2)?;
        let fmt_10_c = self.cached_text_format(design::fonts::scaled_size(10.0), false, 0)?;
        let fmt_10_b_c = self.cached_text_format(design::fonts::scaled_size(10.0), true, 0)?;
        let fmt_9_l = self.cached_text_format(design::fonts::scaled_size(9.0), false, 1)?;

        let tnum_typo = self.tnum_typo.clone();
        let stroke = self.round_stroke.clone();

        let div_c = color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.85);
        let surf_sel_c = if is_dark {
            color_rgba(0xff, 0xff, 0xff, 0.08)
        } else {
            color_rgba(0x00, 0x00, 0x00, 0.05)
        };

        self.draw_chip_to(target, w_px, h_px, |dc| unsafe {
            let p_brush = dc.CreateSolidColorBrush(&fg_p, None)?;
            let s_brush = dc.CreateSolidColorBrush(&fg_s, None)?;
            let tr_brush = dc.CreateSolidColorBrush(&track_c, None)?;
            let div_brush = dc.CreateSolidColorBrush(&div_c, None)?;
            let surf_sel_b = dc.CreateSolidColorBrush(&surf_sel_c, None)?;
            let _prev = set_dpi_transform(dc, dpi);

            let active_sub = match interaction {
                WidgetInteraction::Idle => None,
                WidgetInteraction::Hovered(s) | WidgetInteraction::Pressed(s) => s,
            };
            let cy = height_dips * 0.5;
            let draw_card = |border: Option<Rgb>| {
                draw_chip_card(
                    &card_style,
                    dc,
                    width_dips,
                    height_dips,
                    is_dark,
                    None,
                    interaction,
                    border,
                    border_width_dips,
                )
            };
            let draw_glyph = |glyph: &str, r: D2D_RECT_F, sz: f32, col: Rgb, a: f32| {
                let (col, alpha) = system_colors.map_or((col, a), |(ink, _)| (ink, 1.0));
                draw_fluent_str_d2d(self, dc, glyph, r, sz, col, alpha)
            };
            let draw_brand = |id: &str, r: D2D_RECT_F, col: Rgb| {
                design::brand_paths::draw_brand_logo(&self.d2d_factory, dc, id, r, col, 0.98)
            };
            let measure_text_w = |text: &str, fmt: &IDWriteTextFormat| {
                self.measure_chip_text(text, fmt, height_dips)
            };
            let draw_text_layout =
                |text: &str,
                 fmt: &IDWriteTextFormat,
                 rect: D2D_RECT_F,
                 brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
                 center_ink: bool| {
                    if text.is_empty() {
                        return;
                    }
                    let wtxt: Vec<u16> = text.encode_utf16().collect();
                    let max_w = (rect.right - rect.left).max(1.0);
                    let max_h = (rect.bottom - rect.top).max(1.0);
                    if let Ok(layout) = self
                        .dwrite_factory
                        .CreateTextLayout(&wtxt, fmt, max_w, max_h)
                    {
                        let trimming = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        if let Ok(sign) = self.dwrite_factory.CreateEllipsisTrimmingSign(fmt) {
                            let _ = layout.SetTrimming(&trimming, Some(&sign));
                        }
                        let _ = layout.SetTypography(
                            &tnum_typo,
                            windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: wtxt.len() as u32,
                            },
                        );
                        let y = if center_ink {
                            rect.top + crate::dock::dcomp::text::text_ink_center_offset(&layout)
                        } else {
                            rect.top
                        };
                        dc.DrawTextLayout(
                            Vector2 {
                                X: rect.left,
                                Y: y,
                            },
                            &layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                };
            let draw_text = |text: &str, fmt: &IDWriteTextFormat, rect, brush: &_| {
                draw_text_layout(text, fmt, rect, brush, false);
            };
            let draw_centered_text = |text: &str, fmt: &IDWriteTextFormat, rect, brush: &_| {
                draw_text_layout(text, fmt, rect, brush, true);
            };
            let draw_vdiv = |x: f32, h: f32| {
                let top = cy - h * 0.5;
                dc.FillRectangle(&rect(x, top, x + 1.0, top + h), &div_brush);
            };
            let draw_chip_ratio = |ratio: f32, color: Rgb| -> Result<()> {
                let w = width_dips - 16.0;
                if w <= 2.0 {
                    return Ok(());
                }
                draw_bar(
                    dc,
                    8.0,
                    height_dips - 5.0,
                    w,
                    2.5,
                    1.25,
                    ratio,
                    1.5,
                    &tr_brush,
                    color,
                    0.94,
                )
            };
            // `Simple` and `Custom` chips share the subtle accent-tinted icon well and 2-line layout.
            struct TwoLine<'a> {
                icon: &'a WidgetIcon,
                color: Rgb,
                primary: &'a str,
                secondary: &'a str,
                ratio: Option<f32>,
                primary_format: &'a IDWriteTextFormat,
                secondary_format: &'a IDWriteTextFormat,
            }
            let draw_two_line_chip = |chip: TwoLine<'_>| -> Result<()> {
                draw_card(border_rgb)?;
                let well_sz = 24.0_f32.min(height_dips - 10.0).max(18.0);
                let well_l = 8.0;
                let well_t = cy - well_sz * 0.5;
                let well_b = dc.CreateSolidColorBrush(
                    &color_rgba(
                        chip.color.0,
                        chip.color.1,
                        chip.color.2,
                        if is_dark { 0.16 } else { 0.12 },
                    ),
                    None,
                )?;
                dc.FillRoundedRectangle(
                    &rrect(well_l, well_t, well_l + well_sz, well_t + well_sz, 7.0),
                    &well_b,
                );
                draw_chip_icon(
                    self,
                    &self.d2d_factory,
                    dc,
                    chip.icon,
                    well_l + well_sz * 0.5,
                    cy,
                    13.5,
                    chip.color,
                )?;
                let tx = well_l + well_sz + 7.0;
                let mid = height_dips * 0.50;
                draw_text(
                    chip.primary,
                    chip.primary_format,
                    rect(tx, (mid - 13.5).max(2.0), width_dips - 8.0, mid + 1.0),
                    &p_brush,
                );
                draw_text(
                    chip.secondary,
                    chip.secondary_format,
                    rect(
                        tx,
                        mid - 0.5,
                        width_dips - 8.0,
                        (mid + 13.0).min(height_dips - 4.0),
                    ),
                    &s_brush,
                );
                if let Some(ratio) = chip.ratio {
                    draw_chip_ratio(ratio, chip.color)?;
                }
                Ok(())
            };

            // AI usage content without its card. `width_dips` is the layout width,
            // which exceeds the card's while a collapsible chip is opening.
            let draw_ai_body = |width_dips: f32| -> Result<()> {
                match spec {
                WidgetChipSpec::AiDual {
                    provider_id,
                    brand_color,
                    rows,
                    percent,
                    ..
                } => {
                    draw_brand(provider_id, rect(10.0, cy - 8.0, 26.0, cy + 8.0), brand_color.unwrap_or(pal.text_primary))?;
                    draw_vdiv(32.0, 18.0);
                    let rx = 38.0;
                    let (lbl_r, bl, bw, reset_span) = {
                        // Reserve room for the longest label, measured with the exact
                        // DirectWrite format the label is drawn with.
                        let label_w = rows
                            .iter()
                            .map(|(lbl, _, _, _)| measure_text_w(lbl, &fmt_10_b_l))
                            .fold(0.0_f32, f32::max)
                            + 2.0;
                        ai_dual_row_geometry_with_label(width_dips, label_w)
                    };
                    let muted_tr = dc.CreateSolidColorBrush(
                        &if is_dark {
                            color_rgba(0x7c, 0x86, 0x98, 0.35)
                        } else {
                            color_rgba(pal.text_secondary.0, pal.text_secondary.1, pal.text_secondary.2, 0.28)
                        },
                        None,
                    )?;
                    let n = rows.len().max(1);
                    let (row_h, row_gap) = (13.0_f32, 2.0_f32);
                    let start_y = cy - (n as f32 * row_h + (n.saturating_sub(1) as f32) * row_gap) * 0.5;
                    for (idx, (lbl, used, bar_col, reset_txt)) in rows.iter().enumerate() {
                        let y1 = start_y + idx as f32 * (row_h + row_gap);
                        let y2 = y1 + row_h;
                        draw_text(lbl, &fmt_10_b_l, rect(rx, y1, lbl_r, y2), &s_brush);
                        if bw >= 4.0 {
                            if let Some(used) = used {
                                draw_bar(dc, bl, (y1 + y2) * 0.5 - 2.0, bw, 4.0, 2.0, percent.bar_ratio(*used), 1.0, &muted_tr, *bar_col, 0.98)?;
                            } else {
                                draw_text("—", &fmt_10_l, rect(bl, y1, bl + bw, y2), &s_brush);
                            }
                        }
                        let mut reset_l_min = 0.0_f32;
                        // Only where the chip was widened for it, so the reset time keeps its room.
                        let pct_l = bl + bw + 4.0;
                        let pct_w = ai_dual_percent_dips();
                        let pct_fits = reset_span
                            .is_none_or(|(_, rr)| rr - (pct_l + pct_w) >= 34.0);
                        if pct_fits && let Some(value) = used.and_then(|used| percent.percent(used)) {
                            reset_l_min = pct_l + pct_w;
                            draw_text(&crate::widgets::format_percent(value), &fmt_10_l, rect(pct_l, y1, reset_l_min, y2), &s_brush);
                        }
                        if let Some((rl, rr)) = reset_span {
                            draw_text(reset_txt, &fmt_10_r, rect(rl.max(reset_l_min), y1, rr, y2), &p_brush);
                        }
                    }
                }
                WidgetChipSpec::AiOpenCode { columns } => {
                    let brand_col = crate::widgets::ai_provider_color_for_theme("aiusage_opencode", is_dark);
                    draw_brand("aiusage_opencode", rect(10.0, cy - 8.0, 26.0, cy + 8.0), brand_col)?;
                    draw_vdiv(32.0, 18.0);
                    let (start_x, col_gap) = (39.0, 7.0);
                    let col_w = ai_opencode_column_width(width_dips);
                    let top_y = cy - 28.0_f32.min(height_dips - 6.0) * 0.5;
                    for (ci, (lbl, pct_txt, used, bar_col, reset_txt)) in columns.iter().take(3).enumerate() {
                        let cx_l = start_x + ci as f32 * (col_w + col_gap);
                        // Value first: the percentage keeps its measured width, the label
                        // gets what is left instead of a fixed 45% split.
                        let pct_w = measure_text_w(pct_txt, &fmt_11_b_r) + 2.0;
                        let pct_l = (cx_l + col_w - pct_w).max(cx_l + 12.0).min(cx_l + col_w);
                        let lbl_r = (pct_l - 1.0).max(cx_l);
                        draw_text(lbl, &fmt_10_l, rect(cx_l, top_y, lbl_r, top_y + 12.0), &s_brush);
                        draw_text(pct_txt, &fmt_11_b_r, rect(pct_l, top_y, cx_l + col_w, top_y + 12.0), &p_brush);
                        let by = top_y + 13.5;
                        if let Some(used) = used {
                            draw_bar(dc, cx_l, by, col_w, 3.0, 1.5, design::remaining_quota_ratio(*used), 1.0, &tr_brush, *bar_col, 0.98)?;
                        }
                        draw_text(reset_txt, &fmt_9_l, rect(cx_l, by + 4.0, cx_l + col_w, (by + 15.0).min(height_dips - 2.0)), &s_brush);
                    }
                }
                WidgetChipSpec::AiCopilot {
                    value_text,
                    meta_text,
                    used,
                    bar_color,
                } => {
                    let brand_col = crate::widgets::ai_provider_color_for_theme("aiusage_copilot", is_dark);
                    draw_brand("aiusage_copilot", rect(10.0, cy - 8.0, 26.0, cy + 8.0), brand_col)?;
                    draw_vdiv(32.0, 18.0);
                    let tx = 39.0;
                    if let Some(used) = used {
                        let (content_r, bw, reset_span) = ai_copilot_geometry(width_dips);
                        let mid = height_dips * 0.50;
                        draw_text(
                            value_text,
                            &fmt_11_b_l,
                            rect(tx, (mid - 12.5).max(2.0), content_r, mid + 1.0),
                            &p_brush,
                        );
                        draw_bar(
                            dc,
                            tx,
                            (mid + 3.5).min(height_dips - 6.0),
                            bw,
                            4.0,
                            2.0,
                            design::remaining_quota_ratio(*used),
                            1.0,
                            &tr_brush,
                            *bar_color,
                            0.98,
                        )?;
                        if let Some((rl, rr)) = reset_span
                            && !meta_text.is_empty()
                        {
                            draw_text(
                                meta_text,
                                &fmt_10_r,
                                rect(rl, 0.0, rr, height_dips),
                                &p_brush,
                            );
                        }
                    } else {
                        let status = if meta_text.is_empty() { value_text.as_str() } else { meta_text.as_str() };
                        let avail_w = (width_dips - tx - 8.0).max(24.0);
                        let status_fmt = if measure_text_w(status, &fmt_11_l) <= avail_w {
                            &fmt_11_l
                        } else if measure_text_w(status, &fmt_10_l) <= avail_w {
                            &fmt_10_l
                        } else {
                            &fmt_9_l
                        };
                        draw_text(status, status_fmt, rect(tx, 0.0, width_dips - 8.0, height_dips), &s_brush);
                    }
                }
                WidgetChipSpec::AiBalance {
                    credit_ratio,
                    provider_id,
                    name,
                    brand_color,
                    value_text,
                } => {
                    draw_brand(provider_id, rect(10.0, cy - 8.0, 26.0, cy + 8.0), *brand_color)?;
                    draw_vdiv(32.0, 18.0);
                    let tx = 39.0;
                    let mid = height_dips * 0.49;
                    draw_text(name, &fmt_10_b_l, rect(tx, (mid - 13.0).max(2.0), width_dips - 8.0, mid), &s_brush);
                    draw_text(value_text, &fmt_12_b_l, rect(tx, mid - 0.5, width_dips - 8.0, (mid + 14.0).min(height_dips - 4.0)), &p_brush);
                    if let Some(credit_ratio) = *credit_ratio
                    {
                        draw_chip_ratio(credit_ratio, *brand_color)?;
                    }
                }
                _ => {}
                }
                Ok(())
            };
            if live_active {
                let radius = live_chip_radius(chrome, false, height_dips);
                draw_live_backdrop(dc, (width_dips, height_dips), radius, dark_sky,
                    interaction, (border_rgb, border_width_dips))?;
            } else if has_sky_chrome && chrome != ChipChrome::Bare {
                draw_card(border_rgb)?;
                let radius = match chrome {
                    ChipChrome::FrostedPill => height_dips.min(width_dips) * 0.5,
                    ChipChrome::Glass => GLASS_CHIP_RADIUS_DIPS.min(height_dips * 0.5),
                    _ => card_style.radius(height_dips),
                };
                let bounds = rrect(1.0, 1.0, width_dips - 1.0, height_dips - 1.0, radius);
                if let Some((_, (r, g, b))) = system_colors {
                    let brush = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 1.0), None)?;
                    dc.FillRoundedRectangle(&bounds, &brush);
                }
                if let Some((scene, sky)) = atmosphere {
                    let tint = if card_style.surface.background == SurfaceBackground::TrueBlack {
                        Some(((0, 0, 0), 1.0))
                    } else if matches!(scene, SurfaceAtmosphere::Prayer(_)) {
                        None
                    } else {
                        // Glass and frosted shell chrome can be translucent even when the
                        // widget requests a solid surface. Keep its ink readable on wallpaper.
                        // A fully opaque Solid widget surface (any chrome) draws its own
                        // card fill via draw_chip_card, so no glass tint goes over it.
                        match card_style.surface.background {
                            SurfaceBackground::Solid
                                if card_style.surface.opacity >= 1.0 =>
                            {
                                None
                            }
                            _ => Some((
                                SurfaceAtmosphere::glass_base(dark_sky),
                                SurfaceAtmosphere::GLASS_BASE_ALPHA,
                            )),
                        }
                    };
                    if let Some(((r, g, b), alpha)) = tint {
                        let brush = dc.CreateSolidColorBrush(&color_rgba(r, g, b, alpha), None)?;
                        dc.FillRoundedRectangle(&bounds, &brush);
                    }
                    draw_atmospheric_chip_backdrop(dc, (width_dips, height_dips), radius, sky, dark_sky, interaction, border_rgb)?;
                }
            } else if has_sky_chrome
                && !matches!(
                    spec,
                    WidgetChipSpec::Prayer { .. }
                        | WidgetChipSpec::Calendar { .. }
                )
                && width_dips < 180.0
            {
                draw_card(None)?;
            }
            let reserve_motif = |content_end: f32| -> Result<f32> {
                if let Some((scene, sky)) = atmosphere
                    && chip_motif_fits(width_dips, content_end, chrome)
                    && height_dips >= 22.0
                {
                    dc.PushAxisAlignedClip(
                        &rect(0.0, 0.0, width_dips, height_dips),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    let motif = draw_atmosphere_motif(
                        &self.d2d_factory,
                        dc,
                        width_dips - 15.0,
                        cy,
                        scene,
                        sky,
                        dark_sky,
                        0.22,
                    );
                    dc.PopAxisAlignedClip();
                    motif?;
                    Ok(width_dips - 28.0)
                } else {
                    Ok(width_dips)
                }
            };
            // Single-line Finance chip (`dock-chips-v4.html`): `[16px Brand/Currency Logo] SYMBOL PRICE ±DELTA%`.
            let draw_finance_chip = |logo: FinanceLogoKind<'_>,
                                     symbol: &str,
                                     price: Option<&str>,
                                     delta: Option<&str>,
                                     delta_positive: bool,
                                     stale: bool,
                                     status: &str|
             -> Result<()> {
                let pad_l = if width_dips < 120.0 { 8.0 } else { 10.0 };
                let pad_r = if width_dips < 120.0 { 8.0 } else { 11.0 };
                let logo_sz = 16.0_f32;
                let logo_cx = pad_l + logo_sz * 0.5;
                let logo_r = rect(
                    pad_l,
                    cy - logo_sz * 0.5,
                    pad_l + logo_sz,
                    cy + logo_sz * 0.5,
                );
                let draw_medallion = |bg_rgb: Rgb, path: Option<&str>, fallback: &str| -> Result<()> {
                    let bg_b = dc.CreateSolidColorBrush(
                        &color_rgba(bg_rgb.0, bg_rgb.1, bg_rgb.2, 0.98),
                        None,
                    )?;
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: logo_cx, Y: cy },
                            radiusX: logo_sz * 0.5,
                            radiusY: logo_sz * 0.5,
                        },
                        &bg_b,
                    );
                    let inset = 3.0_f32;
                    let inner = rect(
                        logo_r.left + inset,
                        logo_r.top + inset,
                        logo_r.right - inset,
                        logo_r.bottom - inset,
                    );
                    if let Some(p) = path {
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            p,
                            inner,
                            (0xff, 0xff, 0xff),
                            1.0,
                        );
                    } else {
                        let white_b =
                            dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, 1.0), None)?;
                        let fmt_m =
                            self.cached_text_format(design::fonts::scaled_size(8.5), true, 0)?;
                        draw_centered_text(fallback, &fmt_m, logo_r, &white_b);
                    }
                    Ok(())
                };
                match logo {
                    FinanceLogoKind::Crypto(sym, icon) => {
                        let bg = design::brand_paths::crypto_brand_color(sym)
                            .unwrap_or(pal.widget_accent);
                        let path = design::brand_paths::crypto_brand_path(sym);
                        if path.is_some() {
                            draw_medallion(bg, path, sym)?;
                        } else if let Some(icon) = icon {
                            draw_chip_icon(
                                self,
                                &self.d2d_factory,
                                dc,
                                icon,
                                logo_cx,
                                cy,
                                14.0,
                                bg,
                            )?;
                        } else {
                            let mono: String = sym.chars().take(1).collect();
                            draw_medallion(bg, None, &mono)?;
                        }
                    }
                    FinanceLogoKind::Stock(sym, icon) => {
                        let brand_path = design::brand_paths::stock_brand_path(sym);
                        if let Some(p) = brand_path {
                            let col = if sym.eq_ignore_ascii_case("AAPL") {
                                pal.text_primary
                            } else {
                                design::brand_paths::stock_brand_color(sym)
                                    .unwrap_or(pal.text_primary)
                            };
                            let _ = design::brand_paths::draw_path_data_logo(
                                &self.d2d_factory,
                                dc,
                                p,
                                logo_r,
                                col,
                                0.98,
                            );
                        } else if let Some(WidgetIcon::PathData(p)) = icon {
                            let col = design::brand_paths::stock_brand_color(sym)
                                .unwrap_or(pal.text_primary);
                            let _ = design::brand_paths::draw_path_data_logo(
                                &self.d2d_factory,
                                dc,
                                p,
                                logo_r,
                                col,
                                0.98,
                            );
                        } else {
                            let badge_bg = color_rgba(
                                pal.accent.0,
                                pal.accent.1,
                                pal.accent.2,
                                if is_dark { 0.22 } else { 0.16 },
                            );
                            let badge_b = dc.CreateSolidColorBrush(&badge_bg, None)?;
                            dc.FillRoundedRectangle(
                                &rrect(logo_r.left, logo_r.top, logo_r.right, logo_r.bottom, 5.0),
                                &badge_b,
                            );
                            let monogram: String = sym
                                .chars()
                                .filter(char::is_ascii_alphanumeric)
                                .take(2)
                                .collect();
                            let label = if monogram.is_empty() {
                                "$".to_owned()
                            } else {
                                monogram
                            };
                            let fmt_badge =
                                self.cached_text_format(design::fonts::scaled_size(8.5), true, 0)?;
                            draw_centered_text(&label, &fmt_badge, logo_r, &p_brush);
                        }
                    }
                    FinanceLogoKind::Currency(pair) => {
                        let bg = design::brand_paths::currency_brand_color(pair)
                            .unwrap_or(pal.accent);
                        let path = design::brand_paths::currency_brand_path(pair);
                        let fallback: String = pair
                            .split('/')
                            .next()
                            .unwrap_or(pair)
                            .chars()
                            .take(1)
                            .collect();
                        draw_medallion(bg, path, &fallback)?;
                    }
                }

                let mut x = pad_l + logo_sz + 7.0;
                let right = (width_dips - pad_r).max(x + 12.0);
                let sym_w = measure_text_w(symbol, &fmt_12_b_l);
                if let Some(price_str) = price {
                    let delta_str = delta.filter(|d| !d.is_empty());
                    let delta_w = delta_str.map_or(0.0, |d| measure_text_w(d, &fmt_11_b_r) + 2.0);
                    let price_w = measure_text_w(price_str, &fmt_12_l) + 2.0;
                    let gap = 6.0_f32;
                    let avail = right - x;
                    let pair_w = sym_w + 1.0 + gap + price_w;
                    let show_symbol = pair_w <= avail;
                    let show_delta = delta_str.is_some() && pair_w + gap + delta_w <= avail;
                    if show_symbol {
                        let sym_r = (x + sym_w + 1.0).min(right);
                        draw_text(symbol, &fmt_12_b_l, rect(x, 0.0, sym_r, height_dips), &p_brush);
                        x = (sym_r + gap).min(right);
                    }
                    let price_r = if show_delta {
                        (right - delta_w - gap).max(x + 12.0)
                    } else {
                        right
                    };
                    if price_r > x + 4.0 {
                        draw_text(
                            price_str,
                            if price_w <= price_r - x { &fmt_12_l } else { &fmt_10_l },
                            rect(x, 0.0, price_r, height_dips),
                            &p_brush,
                        );
                    }
                    if show_delta && let Some(d) = delta_str {
                        let col = if stale {
                            pal.warning
                        } else if delta_positive {
                            pal.success
                        } else {
                            pal.danger
                        };
                        let d_brush = dc.CreateSolidColorBrush(
                            &color_rgba(col.0, col.1, col.2, 0.98),
                            None,
                        )?;
                        draw_text(
                            d,
                            &fmt_11_b_r,
                            rect(right - delta_w, 0.0, right, height_dips),
                            &d_brush,
                        );
                    }
                } else {
                    let sym_r = (x + sym_w + 1.0).min(right);
                    draw_text(symbol, &fmt_12_b_l, rect(x, 0.0, sym_r, height_dips), &p_brush);
                    let status_l = sym_r + 6.0;
                    if right - status_l > 16.0 {
                        draw_text(status, &fmt_11_l, rect(status_l, 0.0, right, height_dips), &s_brush);
                    }
                }
                Ok(())
            };
            // Shared Developer & Analytics compact pill (`IslandDevPill` + `Analytics` on Dock chrome).
            let draw_dev_pill = |icon: crate::widgets::IslandDevIcon,
                                 primary: &str,
                                 secondary: Option<&str>,
                                 secondary_positive: bool,
                                 primary_mono: bool,
                                 progress: Option<f32>,
                                 heatmap_strip: Option<&[u8; 14]>|
             -> Result<()> {
                draw_card(border_rgb)?;
                let pad = 10.0_f32;
                let right = (width_dips - pad).max(pad + 20.0);
                let fmt_sec_r =
                    self.cached_text_format(design::fonts::scaled_size(11.5), false, 2)?;
                let mark_col = if chrome == ChipChrome::Bare {
                    pal.text_secondary
                } else {
                    island_dev_brand_color(icon, &pal)
                };
                if let Some(strip) = heatmap_strip {
                    let text_w = measure_text_w(primary, &fmt_11_b_r).clamp(28.0, 64.0);
                    let show_logo = width_dips >= 150.0;
                    let strip_left = if show_logo {
                        let mark_sz = 15.0_f32;
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            island_dev_icon_path(icon),
                            rect(pad, cy - mark_sz * 0.5, pad + mark_sz, cy + mark_sz * 0.5),
                            mark_col,
                            0.94,
                        );
                        pad + mark_sz + 7.0
                    } else {
                        pad
                    };
                    let strip_right = (right - text_w - 8.0).max(strip_left + 20.0);
                    let avail_w = (strip_right - strip_left).max(14.0);
                    let count = strip.len();
                    let gap = 2.0_f32;
                    let cell =
                        ((avail_w - gap * (count as f32 - 1.0)) / count as f32).clamp(4.0, 8.0);
                    let cell_y = (cy - cell * 0.5).round();
                    let palette = design::HeatmapPalette::GitHubGreen;
                    let mut brushes = Vec::with_capacity(5);
                    for level in 0..=4u8 {
                        let (rgb, alpha) = palette.level_rgba(level, is_dark);
                        brushes.push(dc.CreateSolidColorBrush(
                            &color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                            None,
                        )?);
                    }
                    for (i, &raw) in strip.iter().enumerate() {
                        let x = (strip_left + i as f32 * (cell + gap)).round();
                        if x + cell > strip_right + 1.0 {
                            break;
                        }
                        let level = usize::from(raw.min(4));
                        dc.FillRoundedRectangle(
                            &rrect(x, cell_y, x + cell, cell_y + cell, 1.5),
                            &brushes[level],
                        );
                    }
                    draw_text(
                        primary,
                        &fmt_11_b_r,
                        rect(strip_right + 4.0, 0.0, right, height_dips),
                        &p_brush,
                    );
                } else {
                    let mark_sz = 15.0_f32;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        island_dev_icon_path(icon),
                        rect(pad, cy - mark_sz * 0.5, pad + mark_sz, cy + mark_sz * 0.5),
                        mark_col,
                        0.95,
                    );
                    let tx = pad + mark_sz + 8.0;
                    let pri_fmt = if primary_mono {
                        self.dwrite_factory
                            .CreateTextFormat(
                                &HSTRING::from("Cascadia Mono"),
                                None,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                DWRITE_FONT_STYLE_NORMAL,
                                DWRITE_FONT_STRETCH_NORMAL,
                                design::fonts::scaled_size(11.5),
                                &HSTRING::from(design::fonts::ui_locale().as_str()),
                            )
                            .and_then(|fmt| {
                                fmt.SetTextAlignment(
                                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
                                )?;
                                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                                Ok(fmt)
                            })
                            .unwrap_or_else(|_| fmt_12_b_l.clone())
                    } else {
                        fmt_12_b_l.clone()
                    };
                    if let Some(sec) = secondary.filter(|s| !s.is_empty()) {
                        let sec_fmt = if secondary_positive {
                            &fmt_11_b_r
                        } else {
                            &fmt_sec_r
                        };
                        let avail_w = (right - tx).max(0.0);
                        let raw_pri_w = measure_text_w(primary, &pri_fmt);
                        let raw_sec_w = measure_text_w(sec, sec_fmt);
                        let gap = 6.0_f32;
                        if let Some(ratio) = progress {
                            let sec_w = raw_sec_w.clamp(18.0, width_dips * 0.48);
                            let sec_left = (right - sec_w - 2.0).max(tx + 24.0);
                            let pri_w = raw_pri_w.clamp(24.0, 68.0);
                            let bar_l = tx + pri_w + 8.0;
                            let bar_r = sec_left - 8.0;
                            draw_text(
                                primary,
                                &pri_fmt,
                                rect(tx, 0.0, (bar_l - 4.0).max(tx + 12.0), height_dips),
                                &p_brush,
                            );
                            if bar_r - bar_l >= 16.0 {
                                let bar_y = cy - 1.0;
                                let track_brush = dc.CreateSolidColorBrush(
                                    &color_rgba(pal.hover.0, pal.hover.1, pal.hover.2, 0.9),
                                    None,
                                )?;
                                let fill_brush = dc.CreateSolidColorBrush(
                                    &color_rgba(
                                        pal.text_secondary.0,
                                        pal.text_secondary.1,
                                        pal.text_secondary.2,
                                        0.9,
                                    ),
                                    None,
                                )?;
                                dc.FillRoundedRectangle(
                                    &rrect(bar_l, bar_y, bar_r, bar_y + 2.0, 1.0),
                                    &track_brush,
                                );
                                let fill_w = (bar_r - bar_l) * ratio.clamp(0.0, 1.0);
                                if fill_w > 0.5 {
                                    dc.FillRoundedRectangle(
                                        &rrect(bar_l, bar_y, bar_l + fill_w, bar_y + 2.0, 1.0),
                                        &fill_brush,
                                    );
                                }
                            }
                            if secondary_positive {
                                let ok_brush = dc.CreateSolidColorBrush(
                                    &color_rgba(pal.success.0, pal.success.1, pal.success.2, 0.96),
                                    None,
                                )?;
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, right, height_dips),
                                    &ok_brush,
                                );
                            } else {
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, right, height_dips),
                                    &s_brush,
                                );
                            }
                        } else if raw_pri_w + gap + raw_sec_w <= avail_w + 1.0 {
                            // Both primary value and delta fit without truncating the primary count.
                            let sec_left = (right - raw_sec_w - 2.0).max(tx + raw_pri_w + gap);
                            draw_text(
                                primary,
                                &pri_fmt,
                                rect(tx, 0.0, (sec_left - 2.0).max(tx + raw_pri_w), height_dips),
                                &p_brush,
                            );
                            if secondary_positive {
                                let ok_brush = dc.CreateSolidColorBrush(
                                    &color_rgba(pal.success.0, pal.success.1, pal.success.2, 0.96),
                                    None,
                                )?;
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, right, height_dips),
                                    &ok_brush,
                                );
                            } else {
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, right, height_dips),
                                    &s_brush,
                                );
                            }
                        } else {
                            // Narrow/compact chip: keep the primary value fully legible instead of
                            // ellipsizing it into `...` just to show the secondary delta.
                            draw_text(primary, &pri_fmt, rect(tx, 0.0, right, height_dips), &p_brush);
                        }
                    } else {
                        draw_text(primary, &pri_fmt, rect(tx, 0.0, right, height_dips), &p_brush);
                    }
                }
                Ok(())
            };
            match spec {
                WidgetChipSpec::IslandProductivity(chip) => {
                    draw_card(border_rgb)?;
                    self.draw_productivity_chip(dc, chip, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::WorldClock {
                    city,
                    time,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    let (hours, minutes) = split_flip_clock_digits(time);
                    let chip = crate::widgets::island_productivity::ProductivityChip::FlipClock {
                        hours,
                        minutes,
                        tooltip: city.clone(),
                    };
                    self.draw_productivity_chip(dc, &chip, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::Awake {
                    mood,
                    label,
                    remaining,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    let chip = crate::widgets::island_productivity::ProductivityChip::Awake {
                        countdown: remaining.clone().unwrap_or_else(|| label.clone()),
                        active: mood.is_active(),
                    };
                    self.draw_productivity_chip(dc, &chip, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::Clock {
                    layout,
                    time,
                    date,
                    weekday,
                    ..
                } => {
                    use opentaskbar_core::settings::ClockDateLayout;
                    let date_first = *layout == ClockDateLayout::DateFirst;
                    let show_wd = !crate::widgets::clock_weekday_is_redundant(date, weekday);
                    // Layout is measured on the time with every digit as '0', so a
                    // ticking seconds clock keeps one width: otherwise narrow digits
                    // ("11") made room for the sky motif and wide ones took it away,
                    // and the motif blinked in and out from one second to the next.
                    let steady_time = stable_clock_time(time);
                    let clock_glyph = icons::named_glyph("Clock").unwrap_or("\u{E823}");
                    let draw_clock_glyph = |r: D2D_RECT_F, size: f32, col: Rgb, alpha: f32| -> Result<()> {
                        use crate::dock::dcomp::text::{fluent_glyph_format, text_ink_center_offset};
                        let (col, alpha) = system_colors.map_or((col, alpha), |(ink, _)| (ink, 1.0));
                        let fmt = fluent_glyph_format(self, size)?;
                        let glyph: Vec<u16> = clock_glyph.encode_utf16().collect();
                        let layout = self.dwrite_factory.CreateTextLayout(
                            &glyph, &fmt, r.right - r.left, r.bottom - r.top,
                        )?;
                        let brush = dc.CreateSolidColorBrush(&color_rgba(col.0, col.1, col.2, alpha), None)?;
                        dc.DrawTextLayout(
                            Vector2 { X: r.left, Y: r.top + text_ink_center_offset(&layout) },
                            &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                        Ok(())
                    };
                    let bare_row = if chrome == ChipChrome::Bare
                        && (date.is_empty() || *layout != ClockDateLayout::Below)
                    {
                        let date_label = island_clock_date_label(date, weekday);
                        let fmt_date = self.cached_text_format(
                            design::fonts::scaled_size(12.0), false, 1,
                        )?;
                        let time_fmt = if date.is_empty() { &fmt_15_b_l } else { &fmt_14_b_l };
                        let time_w = measure_text_w(&steady_time, time_fmt);
                        let date_w = measure_text_w(&date_label, &fmt_date);
                        let row_w = island_clock_row_width(time_w, date_w);
                        (date.is_empty() || row_w <= width_dips)
                            .then_some((date_label, fmt_date, time_fmt, time_w, date_w, row_w))
                    } else {
                        None
                    };
                    if let Some((date_label, fmt_date, time_fmt, time_w, date_w, row_w)) = bare_row {
                        // Center the measured single row, keeping the date adjacent to the time.
                        let start = ((width_dips - row_w) * 0.5).max(0.0);
                        draw_clock_glyph(
                            rect(start + 6.0, cy - 7.5, start + 21.0, cy + 7.5),
                            13.5,
                            pal.text_secondary,
                            0.78,
                        )?;
                        let first = start + ISLAND_CLOCK_CONTENT_LEFT;
                        let (time_l, date_left) = if date_first && !date_label.is_empty() {
                            (first + date_w + ISLAND_CLOCK_COLUMN_GAP, first)
                        } else {
                            (first, first + time_w + ISLAND_CLOCK_COLUMN_GAP)
                        };
                        let right = width_dips - ISLAND_CLOCK_RIGHT_PAD;
                        let time_r = (time_l + time_w + 2.0).min(right);
                        draw_centered_text(time, time_fmt, rect(time_l, 0.0, time_r, height_dips), &p_brush);
                        if !date_label.is_empty() && date_left < right {
                            draw_centered_text(
                                &date_label,
                                &fmt_date,
                                rect(date_left, 0.0, (date_left + date_w + 2.0).min(right), height_dips),
                                &s_brush,
                            );
                        }
                    } else {
                    let clock_icon_col = surface_ink.unwrap_or(pal.text_secondary);
                    let below = *layout == ClockDateLayout::Below
                        || (!date.is_empty() && (width_dips < 126.0 || chrome == ChipChrome::Bare));
                    if date.is_empty() {
                        // Hidden date style: centered clock icon + crisp tabular time.
                        let time_w = measure_text_w(&steady_time, &fmt_15_b_l);
                        let width_dips = reserve_motif(26.0 + time_w)?;
                        let start_x = ((width_dips - (18.0 + time_w)) * 0.5).max(8.0);
                        draw_clock_glyph(
                            rect(start_x, cy - 8.0, start_x + 15.0, cy + 8.0),
                            14.0,
                            clock_icon_col,
                            0.90,
                        )?;
                        draw_centered_text(
                            time,
                            &fmt_15_b_l,
                            rect(start_x + 18.0, 0.0, width_dips - 6.0, height_dips),
                            &p_brush,
                        );
                    } else if below {
                        // Stacked Below layout (explicit setting or narrow compact chip).
                        let mid = height_dips * 0.54;
                        let sub_line = clock_stacked_date_label(date, weekday);
                        let show_icon = width_dips >= 106.0;
                        let text_width = measure_text_w(&steady_time, &fmt_14_b_l)
                            .max(measure_text_w(&sub_line, &fmt_10_l));
                        let width_dips = reserve_motif(29.0 + text_width)?;
                        let (l, r, t_fmt, s_fmt) = if show_icon {
                            draw_clock_glyph(
                                rect(9.0, cy - 8.0, 24.0, cy + 8.0),
                                14.0,
                                clock_icon_col,
                                0.88,
                            )?;
                            (29.0, width_dips - 8.0, &fmt_14_b_l, &fmt_10_l)
                        } else {
                            (6.0, width_dips - 6.0, &fmt_14_b_c, &fmt_10_c)
                        };
                        draw_text(time, t_fmt, rect(l, (mid - 15.5).max(2.0), r, mid + 1.0), &p_brush);
                        draw_text(
                            &sub_line,
                            s_fmt,
                            rect(l, mid - 0.5, r, (mid + 13.0).min(height_dips - 2.0)),
                            &s_brush,
                        );
                    } else {
                        // Both horizontal orders share the measured columns and divider.
                        draw_clock_glyph(
                            rect(9.0, cy - 8.0, 24.0, cy + 8.0),
                            14.0,
                            clock_icon_col,
                            0.90,
                        )?;
                        let weekday_width = if show_wd { measure_text_w(weekday, &fmt_10_l) } else { 0.0 };
                        let date_w = measure_text_w(date, &fmt_12_b_l).max(weekday_width);
                        let time_w = measure_text_w(&steady_time, &fmt_14_b_l).max(40.0);
                        let (first_w, second_w) = if date_first { (date_w, time_w) } else { (time_w, date_w) };
                        let (first_right, div_x, second_left) = dock_clock_beside_columns(first_w);
                        let right = reserve_motif(second_left + second_w)? - DOCK_CLOCK_RIGHT_PAD;
                        let (time_l, time_r, date_l, date_r) = if date_first {
                            (second_left, right, 28.0, first_right)
                        } else {
                            (28.0, first_right, second_left, right)
                        };
                        draw_centered_text(time, &fmt_14_b_l, rect(time_l, 0.0, time_r, height_dips), &p_brush);
                        draw_vdiv(div_x, 18.0);
                        let mid = height_dips * 0.51;
                        if show_wd {
                            draw_text(
                                date,
                                &fmt_12_b_l,
                                rect(date_l, (mid - 14.5).max(2.0), date_r, mid + 1.0),
                                &p_brush,
                            );
                            draw_text(
                                weekday,
                                &fmt_10_l,
                                rect(
                                    date_l,
                                    mid - 0.5,
                                    date_r,
                                    (mid + 13.0).min(height_dips - 2.0),
                                ),
                                &s_brush,
                            );
                        } else {
                            draw_centered_text(
                                date,
                                &fmt_12_b_l,
                                rect(date_l, 0.0, date_r, height_dips),
                                &p_brush,
                            );
                        }
                    }
                    }
                }
                WidgetChipSpec::Weather {
                    available,
                    icon_only,
                    icon_color,
                    kind,
                    temp,
                    place,
                    condition,
                    today_range,
                    ..
                } => {
                    if !*available {
                        let txt_w = measure_text_w(condition, &fmt_11_l);
                        let total = (18.0 + txt_w).min(width_dips - 16.0);
                        let sx = ((width_dips - total) * 0.5).max(8.0);
                        draw_glyph(
                            "\u{E753}",
                            rect(sx, cy - 8.0, sx + 15.0, cy + 8.0),
                            14.0,
                            pal.text_secondary,
                            0.75,
                        )?;
                        draw_text(
                            condition,
                            &fmt_11_l,
                            rect(sx + 19.0, 0.0, width_dips - 8.0, height_dips),
                            &s_brush,
                        );
                    } else {
                        // 5-state semantic tinted icon well + crisp temp + Place/Condition + optional Hi/Lo.
                        let glyph = match kind {
                            crate::widgets::WeatherKind::Storm => "\u{E945}",
                            crate::widgets::WeatherKind::Snow => "\u{E9CA}",
                            crate::widgets::WeatherKind::Rain => "\u{EB42}",
                            crate::widgets::WeatherKind::Cloudy => "\u{E753}",
                            crate::widgets::WeatherKind::Clear if sky.is_some_and(SurfaceAtmosphere::is_clear_night) && chrome != ChipChrome::Bare => "\u{E708}",
                            crate::widgets::WeatherKind::Clear => "\u{E706}",
                        };
                        if !*icon_only && chrome == ChipChrome::Bare && width_dips >= 180.0 {
                            // Minimized Dynamic Island single-row layout: colored icon + bold temp
                            // + single-line city/condition on the left, Hi/Lo range right-aligned.
                            draw_glyph(
                                glyph,
                                rect(6.0, cy - 9.0, 24.0, cy + 9.0),
                                16.0,
                                *icon_color,
                                0.98,
                            )?;
                            let temp_l = 28.0;
                            let temp_w = measure_text_w(temp, &fmt_15_b_l).clamp(28.0, 56.0);
                            draw_text(
                                temp,
                                &fmt_15_b_l,
                                rect(temp_l, 0.0, temp_l + temp_w + 2.0, height_dips),
                                &p_brush,
                            );
                            let range_str = today_range.as_deref().map(|range| {
                                let mut parts = range.split('/');
                                let hi = parts.next().map(str::trim).unwrap_or("");
                                let lo = parts.next().map(str::trim).unwrap_or("");
                                if !hi.is_empty() && !lo.is_empty() {
                                    format!("↑{hi}  ↓{lo}")
                                } else {
                                    range.to_owned()
                                }
                            });
                            let range_w = range_str
                                .as_deref()
                                .map(|s| measure_text_w(s, &fmt_11_b_r).clamp(44.0, 96.0))
                                .unwrap_or(0.0);
                            let info_l = temp_l + temp_w + 8.0;
                            let info_r = if range_w > 0.0 {
                                (width_dips - range_w - 14.0).max(info_l + 24.0)
                            } else {
                                width_dips - 6.0
                            };
                            let summary = if place.is_empty() {
                                condition.clone()
                            } else if condition.is_empty() {
                                place.clone()
                            } else {
                                format!("{place} · {condition}")
                            };
                            draw_text(
                                &summary,
                                &fmt_11_l,
                                rect(info_l, 0.0, info_r, height_dips),
                                &s_brush,
                            );
                            if let Some(ref rtxt) = range_str {
                                draw_text(
                                    rtxt,
                                    &fmt_11_b_r,
                                    rect(
                                        (width_dips - range_w - 8.0).max(info_r + 4.0),
                                        0.0,
                                        width_dips - 6.0,
                                        height_dips,
                                    ),
                                    &s_brush,
                                );
                            }
                        } else {
                        let weather_col = if dark_sky != is_dark {
                            crate::widgets::weather_icon_color(*kind, dark_sky)
                        } else {
                            *icon_color
                        };
                        let full_layout = !*icon_only && weather_show_range(width_dips);
                        let temp_fmt = if full_layout {
                            &fmt_18_b_l
                        } else {
                            &fmt_15_b_l
                        };
                        let temp_w = measure_text_w(temp, temp_fmt).max(32.0);
                        let well_sz = 26.0_f32.min(height_dips - 8.0).max(20.0);
                        let well_l = if *icon_only {
                            ((width_dips - well_sz - 6.0 - temp_w) * 0.5).max(8.0)
                        } else {
                            8.0
                        };
                        let well_t = cy - well_sz * 0.5;
                        let well_rect = rect(well_l, well_t, well_l + well_sz, well_t + well_sz);
                        let well_b = dc.CreateSolidColorBrush(
                            &color_rgba(
                                weather_col.0,
                                weather_col.1,
                                weather_col.2,
                                if dark_sky { 0.18 } else { 0.13 },
                            ),
                            None,
                        )?;
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: well_rect,
                                radiusX: 7.0,
                                radiusY: 7.0,
                            },
                            &well_b,
                        );
                        draw_glyph(glyph, well_rect, 15.0, weather_col, 0.98)?;
                        let temp_l = well_l + well_sz + 6.0;
                        let temp_r = if *icon_only { width_dips - 8.0 } else { temp_l + temp_w + 2.0 };
                        draw_text(
                            temp,
                            temp_fmt,
                            rect(temp_l, 0.0, temp_r, height_dips),
                            &p_brush,
                        );
                        let px = temp_l + temp_w + 5.0;
                        let show_range = today_range.is_some() && full_layout;
                        let range_w = today_range.as_deref().filter(|_| show_range).map_or(0.0, |range| {
                            crate::widgets::registry::weather_range_column_width(range, |text, bold| {
                                measure_text_w(text, if bold { &fmt_10_b_l } else { &fmt_10_l })
                            })
                        });
                        let right_inset = if show_range { range_w } else { 8.0 };
                        let width_dips = if full_layout {
                            let label_w = measure_text_w(place, &fmt_11_b_l).max(measure_text_w(condition, &fmt_10_l));
                            reserve_motif(px + label_w + right_inset)?
                        } else {
                            width_dips
                        };
                        let pr = width_dips - right_inset;
                        let mid = height_dips * 0.50;
                        if !*icon_only && pr > px + 18.0 {
                            draw_text(
                                place,
                                &fmt_11_b_l,
                                rect(px, (mid - 13.5).max(2.0), pr, mid + 1.0),
                                &p_brush,
                            );
                            draw_text(
                                condition,
                                &fmt_10_l,
                                rect(px, mid - 0.5, pr, (mid + 13.0).min(height_dips - 2.0)),
                                &s_brush,
                            );
                        }
                        if show_range && let Some(range) = today_range {
                            let sep_x = pr + 4.0;
                            draw_vdiv(sep_x, 18.0);
                            let (hi, lo) = range.split_once('/').map_or(("", ""), |(hi, lo)| (hi.trim(), lo.trim()));
                            if !hi.is_empty() && !lo.is_empty() {
                                draw_text(
                                    &format!("↑{hi}"),
                                    &fmt_10_b_l,
                                    rect(sep_x + 6.0, (mid - 13.0).max(2.0), width_dips - 6.0, mid + 0.5),
                                    &p_brush,
                                );
                                draw_text(
                                    &format!("↓{lo}"),
                                    &fmt_10_l,
                                    rect(
                                        sep_x + 6.0,
                                        mid - 0.5,
                                        width_dips - 6.0,
                                        (mid + 13.0).min(height_dips - 2.0),
                                    ),
                                    &s_brush,
                                );
                            } else {
                                draw_text(
                                    range,
                                    &fmt_10_b_l,
                                    rect(sep_x + 6.0, 0.0, width_dips - 6.0, height_dips),
                                    &p_brush,
                                );
                            }
                        }
                        }
                    }
                }
                WidgetChipSpec::Currency {
                    pair,
                    rate,
                    change,
                    change_positive,
                    stale,
                    status,
                } => {
                    draw_card(border_rgb)?;
                    let delta = if *stale {
                        Some(status.as_str())
                    } else {
                        change.as_deref()
                    };
                    draw_finance_chip(
                        FinanceLogoKind::Currency(pair),
                        pair,
                        rate.as_deref(),
                        delta,
                        *change_positive,
                        *stale,
                        status,
                    )?;
                }
                WidgetChipSpec::Crypto {
                    icon,
                    symbol,
                    price,
                    change,
                    change_positive,
                    stale,
                    status,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    draw_finance_chip(
                        FinanceLogoKind::Crypto(symbol, Some(icon)),
                        symbol,
                        price.as_deref(),
                        change.as_deref(),
                        *change_positive,
                        *stale,
                        status,
                    )?;
                }
                WidgetChipSpec::StockMarket {
                    icon,
                    symbol,
                    price,
                    change,
                    change_positive,
                    stale,
                    status,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    draw_finance_chip(
                        FinanceLogoKind::Stock(symbol, Some(icon)),
                        symbol,
                        price.as_deref(),
                        change.as_deref(),
                        *change_positive,
                        *stale,
                        status,
                    )?;
                }
                WidgetChipSpec::DayProgress {
                    ratio,
                    percent,
                    unit,
                } => {
                    draw_card(border_rgb)?;
                    let short_label = unit.split(" · ").next().unwrap_or(unit).trim().to_owned();
                    let pill = crate::widgets::island_system::SystemPill::Day {
                        label: short_label,
                        percent: percent.clone(),
                        ratio: *ratio,
                    };
                    self.draw_system_pill(dc, &pill, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::Timed {
                    is_focus,
                    running: _,
                    text,
                } => {
                    draw_card(border_rgb)?;
                    if *is_focus && chrome != ChipChrome::Bare {
                        // Subtle left-to-right crimson wash (`wash-focus` from `dock-chips-v4.html`).
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: color_rgba(0xd4, 0x54, 0x3b, if is_dark { 0.16 } else { 0.12 }),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.70,
                                color: color_rgba(0xd4, 0x54, 0x3b, 0.0),
                            },
                        ];
                        if let Ok(stop_col) =
                            windows::Win32::Graphics::Direct2D::ID2D1RenderTarget::CreateGradientStopCollection(
                                dc,
                                &stops,
                                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_CLAMP,
                            )
                            && let Ok(wash_brush) = dc.CreateLinearGradientBrush(
                            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: Vector2 { X: 0.0, Y: cy },
                                endPoint: Vector2 { X: width_dips, Y: cy },
                            },
                            None,
                            &stop_col,
                        ) {
                            let radius = match chrome {
                                ChipChrome::FrostedPill => height_dips.min(width_dips) * 0.5,
                                ChipChrome::Glass => GLASS_CHIP_RADIUS_DIPS.min(height_dips * 0.5),
                                _ => card_style.radius(height_dips),
                            };
                            dc.FillRoundedRectangle(
                                &rrect(1.0, 1.0, width_dips - 1.0, height_dips - 1.0, radius),
                                &wash_brush,
                            );
                        }
                    }
                    let is_stopwatch = !*is_focus && text.contains('.');
                    let glyph = if *is_focus {
                        let (is_break, _) = crate::widgets::chip_focus_hint();
                        if is_break { "\u{E708}" } else { "\u{E7C8}" }
                    } else if is_stopwatch {
                        "\u{E916}"
                    } else {
                        "\u{EA8F}"
                    };
                    let pill = crate::widgets::island_system::SystemPill::Timer {
                        glyph,
                        text: text.clone(),
                        focus: *is_focus,
                    };
                    self.draw_system_pill(dc, &pill, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::SystemStats { columns } => {
                    draw_card(border_rgb)?;
                    if columns.is_empty() {
                        draw_text("—", &fmt_11_b_c, rect(8.0, 0.0, width_dips - 8.0, height_dips), &s_brush);
                    } else {
                        let shown = columns.len().min(4);
                        let layout = stats_column_layout(width_dips, shown);
                        let row =
                            stats_row_layout(height_dips, design::fonts::scaled_size(1.0));
                        let label_fmt =
                            self.cached_text_format(row.label_size.max(1.0), false, 1)?;
                        let value_fmt =
                            self.cached_text_format(row.value_size.max(1.0), true, 1)?;
                        let warm_col = if is_dark { pal.warning } else { (0xb4, 0x53, 0x09) };
                        let warm_b = dc.CreateSolidColorBrush(
                            &color_rgba(warm_col.0, warm_col.1, warm_col.2, 0.98),
                            None,
                        )?;
                        for (i, col) in columns.iter().take(shown).enumerate() {
                            let cx_l = layout.pad_x
                                + i as f32 * (layout.column_width + layout.gap);
                            if i > 0 && layout.gap >= 1.0 {
                                draw_vdiv(cx_l - (layout.gap + 1.0) * 0.5, row.divider_h);
                            }
                            draw_text(
                                &col.label,
                                &label_fmt,
                                rect(
                                    cx_l,
                                    row.label_top,
                                    cx_l + layout.text_width,
                                    row.label_bottom,
                                ),
                                &s_brush,
                            );
                            draw_text(
                                &col.value_text,
                                &value_fmt,
                                rect(
                                    cx_l,
                                    row.value_top,
                                    cx_l + layout.text_width,
                                    row.value_bottom,
                                ),
                                if col.warm_text { &warm_b } else { &p_brush },
                            );
                            draw_bar(
                                dc,
                                cx_l,
                                row.bar_y,
                                layout.column_width,
                                row.bar_h,
                                row.bar_h * 0.5,
                                col.ratio,
                                1.5,
                                &tr_brush,
                                col.bar_color,
                                0.96,
                            )?;
                        }
                    }
                }
                WidgetChipSpec::NetSpeed {
                    down,
                    up,
                    down_history,
                    up_history,
                    compact,
                } => {
                    draw_card(border_rgb)?;
                    // Vibrant emerald green for Download (bottom lane) and pink for Upload (top lane).
                    let down_col: (u8, u8, u8) = (0x22, 0xc5, 0x5e);
                    let up_col: (u8, u8, u8) = (0xec, 0x48, 0x99);
                    let rx = if !*compact {
                        let sx = 8.0_f32;
                        let sw = (width_dips * 0.30).clamp(32.0, 44.0);
                        let lane_gap = 2.5_f32;
                        let top_pad = 5.0_f32;
                        let lh = ((height_dips - top_pad * 2.0 - lane_gap) * 0.5).max(8.0);
                        let draw_lane = |samples: &[f32],
                                         ly: f32,
                                         col: (u8, u8, u8)|
                         -> Result<()> {
                            let lane_rr = rrect(sx, ly, sx + sw, ly + lh, 3.0);
                            let lane_bg = dc.CreateSolidColorBrush(
                                &if is_dark {
                                    color_rgba(0xff, 0xff, 0xff, 0.045)
                                } else {
                                    color_rgba(0x00, 0x00, 0x00, 0.04)
                                },
                                None,
                            )?;
                            dc.FillRoundedRectangle(&lane_rr, &lane_bg);

                            if samples.is_empty() {
                                return Ok(());
                            }

                            let pts: Vec<Vector2> = if samples.len() >= 2 {
                                let n = samples.len();
                                samples
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &v)| Vector2 {
                                        X: sx + 1.5 + (i as f32 / (n - 1) as f32) * (sw - 3.0),
                                        Y: (ly + lh - 1.5) - v.clamp(0.0, 1.0) * (lh - 3.5),
                                    })
                                    .collect()
                            } else {
                                let y = (ly + lh - 1.5) - samples[0].clamp(0.0, 1.0) * (lh - 3.5);
                                vec![Vector2 { X: sx + 1.5, Y: y }, Vector2 { X: sx + sw - 1.5, Y: y }]
                            };
                            let build_path = |closed: bool| -> Result<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
                                let path = self.d2d_factory.CreatePathGeometry()?;
                                let sink = path.Open()?;
                                sink.BeginFigure(
                                    pts[0],
                                    if closed {
                                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED
                                    } else {
                                        D2D1_FIGURE_BEGIN_HOLLOW
                                    },
                                );
                                for pair in pts.windows(2) {
                                    let (p0, p1) = (pair[0], pair[1]);
                                    let mx = (p0.X + p1.X) * 0.5;
                                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                                        point1: Vector2 { X: mx, Y: p0.Y },
                                        point2: Vector2 { X: mx, Y: p1.Y },
                                        point3: p1,
                                    });
                                }
                                if closed {
                                    let tip = *pts.last().unwrap_or(&pts[0]);
                                    sink.AddLine(Vector2 { X: tip.X, Y: ly + lh - 1.5 });
                                    sink.AddLine(Vector2 { X: pts[0].X, Y: ly + lh - 1.5 });
                                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                                } else {
                                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                }
                                sink.Close()?;
                                Ok(path.into())
                            };

                            let area = build_path(true)?;
                            let area_b = linear_grad_brush(
                                dc,
                                (sx, ly),
                                (sx, ly + lh),
                                &[
                                    (0.0, color_rgba(col.0, col.1, col.2, 0.34)),
                                    (1.0, color_rgba(col.0, col.1, col.2, 0.03)),
                                ],
                            )?;
                            dc.FillGeometry(&area, &area_b, None);

                            let line = build_path(false)?;
                            let line_b = dc.CreateSolidColorBrush(
                                &color_rgba(col.0, col.1, col.2, 0.98),
                                None,
                            )?;
                            dc.DrawGeometry(&line, &line_b, 1.35, Some(&stroke));
                            if let Some(&tip) = pts.last() {
                                dc.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: tip,
                                        radiusX: 1.4,
                                        radiusY: 1.4,
                                    },
                                    &line_b,
                                );
                            }
                            Ok(())
                        };

                        draw_lane(up_history, top_pad, up_col)?;
                        draw_lane(down_history, top_pad + lh + lane_gap, down_col)?;
                        draw_vdiv(sx + sw + 5.5, (height_dips - 12.0).max(16.0));
                        sx + sw + 11.5
                    } else {
                        8.0
                    };

                    let mid = height_dips * 0.5;
                    let num_x = rx + 12.5;
                    let (unit_x, num_fmt) = if *compact {
                        // Reserve space for the longest supported unit even when both
                        // current readings use shorter units, so unit positions never jump.
                        let unit_w = measure_text_w("Mbit/s", &fmt_10_l)
                            .max(design::fonts::scaled_size(30.0));
                        let num_w = compact_netspeed_number_width(width_dips, unit_w);
                        (num_x + num_w + 2.0, &fmt_11_b_r)
                    } else {
                        let unit_w = [down.as_str(), up.as_str()]
                            .iter()
                            .map(|t| t.rsplit_once(' ').map_or(0.0, |(_, unit)| measure_text_w(unit, &fmt_10_l)))
                            .fold(0.0_f32, f32::max);
                        ((width_dips - 7.0 - unit_w).max(rx + 36.0), &fmt_11_b_l)
                    };
                    for (glyph, col, text, y_top, y_bot, num_top, num_bot) in [
                        ("\u{E74A}", up_col, up.as_str(), (mid - 14.0).max(2.0), mid, (mid - 15.0).max(2.0), mid + 1.0),
                        ("\u{E74B}", down_col, down.as_str(), mid, (mid + 14.0).min(height_dips - 2.0), mid - 1.0, (mid + 15.0).min(height_dips - 2.0)),
                    ] {
                        let (num, unit) = text.rsplit_once(' ').unwrap_or((text, ""));
                        draw_glyph(glyph, rect(rx, y_top, rx + 11.0, y_bot), 9.5, col, 0.98)?;
                        draw_text(num, num_fmt, rect(num_x, num_top, unit_x - 2.0, num_bot), &p_brush);
                        draw_text(unit, &fmt_10_l, rect(unit_x, y_top, width_dips - 5.0, num_bot.min(y_bot + 1.0)), &s_brush);
                    }
                }
                WidgetChipSpec::BatteryLiquid {
                    present,
                    percent,
                    charging,
                    wave_phase,
                } => {
                    // Exact reference BatteryWidget.cs horizontal liquid-fill card with scrolling sinusoidal
                    // meniscus wave + -22deg skewed left-to-right charging sheen!
                    if !*present {
                        draw_card(border_rgb)?;
                        let sx = ((width_dips - 36.0) * 0.5).max(8.0);
                        draw_glyph("\u{E83E}", rect(sx, cy - 8.0, sx + 15.0, cy + 8.0), 14.0, pal.text_secondary, 0.90)?;
                        draw_text("AC", &fmt_12_b_l, rect(sx + 18.0, 0.0, width_dips - 6.0, height_dips), &s_brush);
                    } else {
                        let effective_border = if border_rgb.is_none() && *percent <= 25 {
                            Some(pal.danger)
                        } else {
                            border_rgb
                        };
                        draw_card(effective_border)?;

                        let (bx, by) = (4.0_f32, 4.0_f32);
                        let bw = (width_dips - 12.5).max(12.0);
                        let bh = (height_dips - 8.0).max(12.0);
                        let br = (bh * 0.28).min(8.5);
                        let chamber_rr = rrect(bx, by, bx + bw, by + bh, br);
                        let chamber_bg = dc.CreateSolidColorBrush(
                            &if is_dark {
                                color_rgba(0x00, 0x00, 0x00, 0.28)
                            } else {
                                color_rgba(0x18, 0x18, 0x1b, 0.085)
                            },
                            None,
                        )?;
                        dc.FillRoundedRectangle(&chamber_rr, &chamber_bg);

                        // Aurora-aligned palette: (left_col, right_col, glow_col, back_wave_col)
                        let (left_c, right_c, glow_c, back_c) = if *percent <= 25 {
                            ((0xc2_u8, 0x30_u8, 0x42_u8), (0xec, 0x5e, 0x6c), (0xf8, 0x71, 0x71), (0xf4, 0x80, 0x8a))
                        } else if *percent <= 50 {
                            ((0xc0_u8, 0x7e_u8, 0x22_u8), (0xf2, 0xb8, 0x4e), (0xfb, 0xbf, 0x24), (0xf5, 0xc8, 0x70))
                        } else {
                            ((0x1d_u8, 0x94_u8, 0x86_u8), (0x44, 0xd6, 0xb8), (0x2d, 0xd4, 0xbf), (0x60, 0xe2, 0xc8))
                        };

                        // Subtle right-side micro battery terminal nub.
                        let nub_h = (bh * 0.36).round().max(6.0);
                        let nub_y = by + (bh - nub_h) * 0.5;
                        let nub_col = if *percent >= 98 {
                            color_rgba(right_c.0, right_c.1, right_c.2, 0.95)
                        } else if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.24)
                        } else {
                            color_rgba(0x18, 0x18, 0x1b, 0.22)
                        };
                        let nub_b = dc.CreateSolidColorBrush(&nub_col, None)?;
                        dc.FillRoundedRectangle(&rrect(bx + bw + 1.6, nub_y, bx + bw + 4.0, nub_y + nub_h, 1.2), &nub_b);

                        // Clip liquid fill, meniscus glow, bubbles, and sheen strictly to the chamber.
                        let edge_x = bx + bw * battery_fill_fraction(*percent);
                        let amp = if *percent <= 4 { 0.0 } else { 2.8_f32.min((edge_x - bx) * 0.30) };

                        let chamber_mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                            .d2d_factory
                            .CreateRoundedRectangleGeometry(&chamber_rr)?
                            .into();
                        let layer_params = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                            contentBounds: chamber_rr.rect,
                            geometricMask: std::mem::ManuallyDrop::new(Some(chamber_mask)),
                            maskAntialiasMode: windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.0,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
                        };
                        let _layer = DrawingLayer::push(dc, layer_params);

                        // 1. Soft ambient glow halo along the meniscus into the empty side.
                        if *percent > 4 && *percent < 98 {
                            let glow_b = linear_grad_brush(
                                dc,
                                (edge_x - 10.0, by),
                                (edge_x + 12.0, by),
                                &[
                                    (0.0, color_rgba(glow_c.0, glow_c.1, glow_c.2, 0.0)),
                                    (0.5, color_rgba(glow_c.0, glow_c.1, glow_c.2, 0.44)),
                                    (1.0, color_rgba(glow_c.0, glow_c.1, glow_c.2, 0.0)),
                                ],
                            )?;
                            dc.FillRectangle(&rect(edge_x - 10.0, by, edge_x + 12.0, by + bh), &glow_b);
                        }

                        let build_wave = |ex: f32, wave_amp: f32, phase: f32, filled: bool| -> Result<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
                            let half = bh * 0.5;
                            let y0 = by - phase.rem_euclid(1.0) * bh;
                            let path = self.d2d_factory.CreatePathGeometry()?;
                            let sink = path.Open()?;
                            if filled {
                                sink.BeginFigure(Vector2 { X: bx, Y: y0 }, windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
                                sink.AddLine(Vector2 { X: ex, Y: y0 });
                            } else {
                                sink.BeginFigure(Vector2 { X: ex, Y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                            }
                            for period in 0..2 {
                                let base_y = y0 + period as f32 * bh;
                                for (sign, seg_y) in [(1.0_f32, base_y), (-1.0_f32, base_y + half)] {
                                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                                        point1: Vector2 { X: ex + sign * wave_amp, Y: seg_y + half * 0.36 },
                                        point2: Vector2 { X: ex + sign * wave_amp, Y: seg_y + half * 0.64 },
                                        point3: Vector2 { X: ex, Y: seg_y + half },
                                    });
                                }
                            }
                            if filled {
                                sink.AddLine(Vector2 { X: bx, Y: y0 + bh * 2.0 });
                                sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                            } else {
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            }
                            sink.Close()?;
                            Ok(path.into())
                        };

                        // 2. Secondary out-of-phase depth wave while charging below 100%.
                        if *charging && *percent > 4 && *percent < 100 {
                            let back_geom: windows::Win32::Graphics::Direct2D::ID2D1Geometry =
                                build_wave((edge_x + 2.2).min(bx + bw), amp * 0.85, *wave_phase + 0.45, true)?.into();
                            let back_b = dc.CreateSolidColorBrush(&color_rgba(back_c.0, back_c.1, back_c.2, 0.34), None)?;
                            dc.FillGeometry(&back_geom, &back_b, None);
                        }

                        if *percent > 0 {
                            // 3. Primary liquid fill with horizontal brightening toward the active edge.
                            let liq_b = linear_grad_brush(
                                dc,
                                (bx, by),
                                (edge_x.max(bx + 1.0), by + bh * 0.5),
                                &[
                                    (0.0, color_rgba(left_c.0, left_c.1, left_c.2, 0.96)),
                                    (1.0, color_rgba(right_c.0, right_c.1, right_c.2, 0.98)),
                                ],
                            )?;
                            let liquid_geom: windows::Win32::Graphics::Direct2D::ID2D1Geometry =
                                if *charging && *percent > 4 && *percent < 100 {
                                    build_wave(edge_x, amp, *wave_phase, true)?.into()
                                } else {
                                    self.d2d_factory
                                        .CreateRectangleGeometry(&rect(bx, by, edge_x, by + bh))?
                                        .into()
                                };
                            dc.FillGeometry(&liquid_geom, &liq_b, None);

                            // 4. Top glass gloss inside the liquid fill.
                            let gloss_b = linear_grad_brush(
                                dc,
                                (bx, by),
                                (bx, by + bh * 0.46),
                                &[
                                    (0.0, color_rgba(0xff, 0xff, 0xff, 0.22)),
                                    (1.0, color_rgba(0xff, 0xff, 0xff, 0.0)),
                                ],
                            )?;
                            dc.FillGeometry(&liquid_geom, &gloss_b, None);

                            // 5. Charging micro-particles + -22deg skewed sheen clipped to liquid fill.
                            if *charging {
                                if edge_x - bx > 18.0 {
                                    let span = (edge_x - bx - 8.0).max(4.0);
                                    for i in 0..3 {
                                        let p = (*wave_phase + i as f32 * 0.33).rem_euclid(1.0);
                                        let px = bx + 4.0 + p * span;
                                        let py = by
                                            + bh * (0.28 + i as f32 * 0.22)
                                            + (p * std::f32::consts::TAU + i as f32).sin() * 2.0;
                                        let alpha = (p * std::f32::consts::PI).sin() * 0.36;
                                        if alpha > 0.02 {
                                            let pb = dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, alpha), None)?;
                                            dc.FillEllipse(
                                                &D2D1_ELLIPSE { point: Vector2 { X: px, Y: py }, radiusX: 1.35, radiusY: 1.35 },
                                                &pb,
                                            );
                                        }
                                    }
                                }
                                let sheen_w = 48.0_f32;
                                let t = (wave_phase / 0.875).clamp(0.0, 1.0);
                                let eased = if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 };
                                let start_x = bx - sheen_w - 20.0;
                                let sx = start_x + (edge_x + 20.0 - start_x) * eased;
                                let sheen_b = linear_grad_brush(
                                    dc,
                                    (sx, by),
                                    (sx + sheen_w, by + bh * 0.42),
                                    &[
                                        (0.0, color_rgba(0xff, 0xff, 0xff, 0.0)),
                                        (0.35, color_rgba(0xff, 0xff, 0xff, 0.10)),
                                        (0.50, color_rgba(0xff, 0xff, 0xff, 0.24)),
                                        (0.65, color_rgba(0xff, 0xff, 0xff, 0.10)),
                                        (1.0, color_rgba(0xff, 0xff, 0xff, 0.0)),
                                    ],
                                )?;
                                dc.FillGeometry(&liquid_geom, &sheen_b, None);
                            }

                            // 6. Crisp meniscus highlight line along the liquid edge.
                            if *percent > 4 && *percent < 99 {
                                let edge_b = dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, 0.44), None)?;
                                if *charging {
                                    let edge_geom: windows::Win32::Graphics::Direct2D::ID2D1Geometry =
                                        build_wave(edge_x, amp, *wave_phase, false)?.into();
                                    dc.DrawGeometry(&edge_geom, &edge_b, 1.1, Some(&stroke));
                                } else {
                                    dc.DrawLine(
                                        Vector2 { X: edge_x - 0.5, Y: by },
                                        Vector2 { X: edge_x - 0.5, Y: by + bh },
                                        &edge_b,
                                        1.1,
                                        None,
                                    );
                                }
                            }

                        }
                        drop(_layer);

                        // Recessed inner hairline stroke around the capsule chamber.
                        let chamber_rim_b = dc.CreateSolidColorBrush(
                            &if is_dark {
                                color_rgba(0xff, 0xff, 0xff, 0.12)
                            } else {
                                color_rgba(0x18, 0x18, 0x1b, 0.10)
                            },
                            None,
                        )?;
                        dc.DrawRoundedRectangle(
                            &rrect(bx + 0.5, by + 0.5, bx + bw - 0.5, by + bh - 0.5, (br - 0.5).max(1.0)),
                            &chamber_rim_b,
                            0.85,
                            None,
                        );
                        draw_chip_overlay(dc, width_dips, height_dips, is_dark, interaction)?;

                        let mid_light_meniscus = !is_dark && (35..=70).contains(percent);
                        let use_dark_ink = !is_dark && *percent < 35;
                        let fg_rgb = if use_dark_ink { pal.text_primary } else { (0xff, 0xff, 0xff) };
                        let fg_a = if use_dark_ink { 0.94 } else { 0.98 };
                        let fg_b = dc.CreateSolidColorBrush(&color_rgba(fg_rgb.0, fg_rgb.1, fg_rgb.2, fg_a), None)?;
                        let sh_b = dc.CreateSolidColorBrush(&color_rgba(0, 0, 0, 0.32), None)?;

                        let label = crate::widgets::format_percent(*percent);
                        let chamber_cx = bx + bw * 0.5;
                        if mid_light_meniscus {
                            let pill_w = (measure_text_w(&label, &fmt_13_b_l) + if *charging { 20.0 } else { 12.0 })
                                .min(bw - 4.0);
                            let pill_h = 18.0_f32.min(bh - 4.0);
                            let pill_b = dc.CreateSolidColorBrush(&color_rgba(0x0f, 0x17, 0x2a, 0.34), None)?;
                            dc.FillRoundedRectangle(
                                &rrect(chamber_cx - pill_w * 0.5, cy - pill_h * 0.5, chamber_cx + pill_w * 0.5, cy + pill_h * 0.5, 6.0),
                                &pill_b,
                            );
                        }
                        if *charging {
                            let bolt_w = 12.0;
                            let start_x = chamber_cx - (bolt_w + measure_text_w(&label, &fmt_13_b_l).max(22.0)) * 0.5;
                            if !use_dark_ink {
                                draw_glyph("\u{E945}", rect(start_x, cy - 5.0, start_x + 11.5, cy + 7.0), 11.0, (0, 0, 0), 0.32)?;
                                draw_text(&label, &fmt_13_b_l, rect(start_x + bolt_w, 1.0, bx + bw - 2.0, height_dips + 1.0), &sh_b);
                            }
                            draw_glyph("\u{E945}", rect(start_x, cy - 6.0, start_x + 11.5, cy + 6.0), 11.0, fg_rgb, fg_a)?;
                            draw_text(&label, &fmt_13_b_l, rect(start_x + bolt_w, 0.0, bx + bw - 2.0, height_dips), &fg_b);
                        } else {
                            if !use_dark_ink {
                                draw_text(&label, &fmt_13_b_c, rect(bx, 1.0, bx + bw, height_dips + 1.0), &sh_b);
                            }
                            draw_text(&label, &fmt_13_b_c, rect(bx, 0.0, bx + bw, height_dips), &fg_b);
                        }
                    }
                }
                WidgetChipSpec::Bluetooth { devices } => {
                    draw_card(border_rgb)?;
                    if devices.is_empty() {
                        let sx = ((width_dips - 30.0) * 0.5).max(8.0);
                        draw_glyph("\u{E702}", rect(sx, cy - 7.5, sx + 14.0, cy + 7.5), 13.5, pal.text_secondary, 0.72)?;
                        draw_text("—", &fmt_11_b_l, rect(sx + 16.0, 0.0, width_dips - 6.0, height_dips), &s_brush);
                    } else {
                        let count = devices.len();
                        let em = if is_dark { (0x34, 0xd3, 0x99) } else { (0x05, 0x96, 0x69) };
                        let bar_y = (height_dips - 6.0).max(height_dips * 0.78);
                        for (i, (kind, pct, low, charging)) in
                            devices.iter().take(crate::widgets::BLUETOOTH_MAX_TILES).enumerate()
                        {
                            let (tx, tile_w) = crate::widgets::bluetooth_tile_span(width_dips, count, i);
                            if i > 0 {
                                draw_vdiv(tx - 1.5, 18.0);
                            }
                            let bar_col = if *low { pal.warning } else if *charging { em } else { pal.accent };
                            draw_glyph(
                                kind.fluent_glyph(),
                                rect(tx + 2.0, cy - 9.0, tx + 17.0, cy + 6.0),
                                13.5,
                                if *low { pal.warning } else { pal.text_secondary },
                                0.94,
                            )?;
                            let val_col = if *low { pal.warning } else if *charging { em } else { pal.text_primary };
                            let vb = dc.CreateSolidColorBrush(&color_rgba(val_col.0, val_col.1, val_col.2, 0.98), None)?;
                            let pct_str = crate::widgets::format_percent(*pct);
                            let show_bolt = *charging && tile_w >= 62.0;
                            let pct_l = tx + 18.0;
                            let pct_r = if show_bolt { tx + tile_w - 13.0 } else { tx + tile_w - 2.0 };
                            let avail_w = (pct_r - pct_l).max(1.0);
                            let pct_fmt = if measure_text_w(&pct_str, &fmt_11_b_l) <= avail_w {
                                &fmt_11_b_l
                            } else if measure_text_w(&pct_str, &fmt_10_b_l) <= avail_w {
                                &fmt_10_b_l
                            } else {
                                &fmt_9_l
                            };
                            draw_text(&pct_str, pct_fmt, rect(pct_l, 0.0, pct_r, bar_y), &vb);
                            if show_bolt {
                                draw_glyph("\u{E945}", rect(tx + tile_w - 12.0, cy - 7.5, tx + tile_w - 1.0, cy + 4.5), 9.5, em, 0.96)?;
                            }
                            draw_bar(
                                dc,
                                tx + 4.0,
                                bar_y,
                                (tile_w - 8.0).max(8.0),
                                2.0,
                                1.0,
                                *pct as f32 / 100.0,
                                1.5,
                                &tr_brush,
                                bar_col,
                                0.95,
                            )?;
                        }
                    }
                }
                WidgetChipSpec::Storage { drives } => {
                    draw_card(border_rgb)?;
                    if drives.is_empty() {
                        draw_text("—", &fmt_11_b_c, rect(10.0, 0.0, width_dips - 10.0, height_dips), &s_brush);
                    } else {
                        let count = drives.len().min(3);
                        let (pad_x, gap) = (8.0_f32, 8.0_f32);
                        let seg_w = ((width_dips - pad_x * 2.0 - gap * (count.saturating_sub(1) as f32)) / count as f32).max(40.0);
                        let bar_y = (height_dips - 6.0).max(height_dips * 0.78);
                        for (i, (letter, pair)) in drives.iter().take(3).enumerate() {
                            let sx = pad_x + i as f32 * (seg_w + gap);
                            if i > 0 {
                                draw_vdiv(sx - gap * 0.5, 18.0);
                            }
                            let used_ratio = match data {
                                ChipPaintData::Storage(ratios) => ratios.get(letter).copied(),
                                _ => crate::widgets::chip_storage_ratio(letter),
                            };
                            let bar_col = match used_ratio {
                                Some(r) if r >= 0.90 => pal.danger,
                                Some(r) if r >= 0.75 => pal.warning,
                                _ => pal.accent,
                            };
                            let percent_label = used_ratio.map_or_else(
                                || "—".to_owned(),
                                |r| crate::widgets::format_percent((r * 100.0).round() as u32),
                            );
                            let letter_w = (measure_text_w(letter, &fmt_11_b_l) + 2.0).min(seg_w);
                            let percent_w = measure_text_w(&percent_label, &fmt_11_b_r) + 2.0;
                            let percent_l = (sx + seg_w - percent_w)
                                .max(sx + letter_w + 2.0)
                                .min(sx + seg_w);
                            draw_text(letter, &fmt_11_b_l, rect(sx, 3.0, sx + letter_w, 16.0), &p_brush);
                            draw_text(&percent_label, &fmt_11_b_r, rect(percent_l, 3.0, sx + seg_w, 16.0), &s_brush);
                            draw_text(pair, &fmt_10_l, rect(sx, 15.0, sx + seg_w, bar_y - 1.0), &s_brush);
                            if let Some(ratio) = used_ratio {
                                draw_bar(dc, sx, bar_y, seg_w, 2.0, 1.0, ratio, 1.5, &tr_brush, bar_col, 0.95)?;
                            }
                        }
                    }
                }
                WidgetChipSpec::Media {
                    title,
                    artist,
                    position_text,
                    duration_text,
                    progress,
                } => {
                    let hint = match data {
                        ChipPaintData::Media(hint) => hint.clone(),
                        _ => crate::widgets::chip_media_hint(),
                    };
                    let is_bare = chrome == ChipChrome::Bare;
                    if !is_bare {
                        if hint.adaptive_backdrop_active && hint.has_media {
                            // Adaptive ambient gradient sits in a dedicated DirectComposition visual
                            // behind this foreground surface. Paint a translucent contrast scrim
                            // clipped to the exact card radius so text/icons remain crisp at 100%
                            // intensity without redrawing the backdrop on foreground updates.
                            let r = card_style.radius(height_dips);
                            let card_rr = rrect(0.5, 0.5, width_dips - 0.5, height_dips - 0.5, r);
                            let (scrim_rgb, scrim_alpha) =
                                crate::widgets::media_ambient::adaptive_scrim_for_foreground(
                                    pal.text_primary,
                                );
                            let scrim =
                                color_rgba(scrim_rgb.0, scrim_rgb.1, scrim_rgb.2, scrim_alpha);
                            let scrim_b = dc.CreateSolidColorBrush(&scrim, None)?;
                            dc.FillRoundedRectangle(&card_rr, &scrim_b);
                            if let Some(border) = border_rgb
                                && border_width_dips > 0.0
                            {
                                let rim_col = color_rgba(border.0, border.1, border.2, 0.85);
                                let rim_b = dc.CreateSolidColorBrush(&rim_col, None)?;
                                dc.DrawRoundedRectangle(
                                    &card_rr,
                                    &rim_b,
                                    border_width_dips,
                                    None,
                                );
                            }
                            draw_chip_overlay(dc, width_dips, height_dips, is_dark, interaction)?;
                        } else {
                            draw_card(border_rgb)?;
                        }
                    }
                    let has_timeline_row = !is_bare
                        && hint.has_media
                        && (hint.timeline_status.is_ready() || hint.timeline_status.is_live());
                    let bottom_reserve = if has_timeline_row { 14.0_f32 } else { 0.0_f32 };
                    let top_band_h = (height_dips - bottom_reserve).max(16.0);
                    let art_sz = if is_bare {
                        26.0_f32.min(top_band_h - 4.0).max(18.0)
                    } else {
                        28.0_f32.min(top_band_h - 6.0).max(14.0)
                    };
                    let art_y = if has_timeline_row {
                        ((top_band_h - art_sz) * 0.5).max(3.0)
                    } else {
                        cy - art_sz * 0.5
                    };
                    let art_rect = rect(7.0, art_y, 7.0 + art_sz, art_y + art_sz);
                    let art_rr = D2D1_ROUNDED_RECT { rect: art_rect, radiusX: 7.0, radiusY: 7.0 };
                    let decoded_cover = hint.cover_pixels.clone().or_else(|| {
                        hint.cover_path.as_ref().and_then(|path| {
                            crate::widgets::widget_icons::load_bgra(std::path::Path::new(path))
                        })
                    });
                    let mut drew_cover = false;
                    if let Some(decoded) = decoded_cover {
                        let (bw, bh, pixels) = &*decoded;
                        let props = D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            ..Default::default()
                        };
                        if let Some(pitch) = bgra_upload_pitch(*bw, *bh, pixels.len())
                            && let Ok(bitmap) = dc.CreateBitmap(
                                D2D_SIZE_U { width: *bw, height: *bh },
                                Some(pixels.as_ptr().cast()),
                                pitch,
                                &props,
                            )
                        {
                            let mask: windows::Win32::Graphics::Direct2D::ID2D1Geometry = self
                                .d2d_factory
                                .CreateRoundedRectangleGeometry(&art_rr)?
                                .into();
                            let lp = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                                contentBounds: art_rect,
                                geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                                maskAntialiasMode: windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                maskTransform: Matrix3x2::identity(),
                                opacity: 1.0,
                                opacityBrush: std::mem::ManuallyDrop::new(None),
                                layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
                            };
                            let _layer = DrawingLayer::push(dc, lp);
                            dc.DrawBitmap(&bitmap, Some(&art_rect), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                            drop(_layer);
                            drew_cover = true;
                        }
                    }
                    if !drew_cover {
                        let (g0, g1) = if hint.has_media && hint.playing {
                            (
                                color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.85),
                                color_rgba(pal.widget_blue.0, pal.widget_blue.1, pal.widget_blue.2, 0.90),
                            )
                        } else if is_dark {
                            (color_rgba(0x47, 0x55, 0x69, 0.72), color_rgba(0x33, 0x41, 0x55, 0.85))
                        } else {
                            (color_rgba(0x94, 0xa3, 0xb8, 0.55), color_rgba(0x64, 0x74, 0x8b, 0.70))
                        };
                        let grad = linear_grad_brush(
                            dc,
                            (art_rect.left, art_rect.top),
                            (art_rect.right, art_rect.bottom),
                            &[(0.0, g0), (1.0, g1)],
                        )?;
                        dc.FillRoundedRectangle(&art_rr, &grad);
                        let glyph_sz = (art_sz * 0.52).clamp(11.0, 16.0);
                        draw_glyph(
                            "\u{E8D6}",
                            art_rect,
                            glyph_sz,
                            if is_dark {
                                (0xf8, 0xfa, 0xfc)
                            } else {
                                (0xff, 0xff, 0xff)
                            },
                            0.92,
                        )?;
                    }


                    let info_l = 7.0 + art_sz + 8.0;
                    let bh = 26.0_f32.min(height_dips - 8.0).max(20.0);
                    let by = cy - bh * 0.5;
                    let accent_rgb = pal.widget_accent;
                    if !hint.has_media {
                        let play_w = 26.0_f32;
                        let play_x = (width_dips - play_w - 7.0).max(info_l + 24.0);
                        let avail_w = (play_x - 6.0 - info_l).max(24.0);
                        let idle_fmt = if measure_text_w(title, &fmt_11_l) <= avail_w {
                            &fmt_11_l
                        } else if measure_text_w(title, &fmt_10_l) <= avail_w {
                            &fmt_10_l
                        } else {
                            &fmt_9_l
                        };
                        draw_text(title, idle_fmt, rect(info_l, 0.0, play_x - 6.0, height_dips), &s_brush);
                        let play_rect = rect(play_x, by, play_x + play_w, by + bh);
                        let play_rr = D2D1_ROUNDED_RECT { rect: play_rect, radiusX: 7.0, radiusY: 7.0 };
                        let play_hov = matches!(active_sub, Some(2 | 3));
                        if play_hov {
                            let hb = dc.CreateSolidColorBrush(
                                &if is_dark { color_rgba(0xff, 0xff, 0xff, 0.16) } else { color_rgba(0x00, 0x00, 0x00, 0.11) },
                                None,
                            )?;
                            dc.FillRoundedRectangle(&play_rr, &hb);
                        } else {
                            dc.FillRoundedRectangle(&play_rr, &surf_sel_b);
                        }
                        draw_glyph(
                            "\u{E768}",
                            play_rect,
                            11.5,
                            if play_hov { pal.text_primary } else { pal.text_secondary },
                            0.90,
                        )?;
                    } else {
                        let controls_l =
                            (width_dips - if is_bare { 98.0 } else { 88.0 }).max(info_l + 24.0);
                        let text_r = controls_l - 6.0;
                        let mid = top_band_h * 0.50;
                        let show_artist = top_band_h >= 28.0 && !artist.is_empty();
                        let title_bottom = if show_artist { mid + 2.0 } else { top_band_h };
                        let title_top = if show_artist { 3.0 } else { 0.0 };
                        draw_text(
                            title,
                            &fmt_11_b_l,
                            rect(info_l, title_top, text_r, title_bottom),
                            &p_brush,
                        );
                        if show_artist {
                            draw_text(
                                artist,
                                &fmt_10_l,
                                rect(info_l, mid + 1.0, text_r, top_band_h),
                                &s_brush,
                            );
                        }
                        if has_timeline_row && hint.timeline_status.is_ready() {
                            let raw_elapsed = measure_text_w(position_text, &fmt_9_l);
                            let raw_duration = measure_text_w(duration_text, &fmt_9_l);
                            let row = crate::widgets::media_timeline_row_layout(
                                width_dips,
                                height_dips,
                                raw_elapsed,
                                raw_duration,
                            );
                            draw_text(
                                position_text,
                                &fmt_9_l,
                                rect(row.elapsed_left, row.text_top, row.elapsed_right, row.text_bottom),
                                &s_brush,
                            );
                            draw_text(
                                duration_text,
                                &fmt_9_l,
                                rect(row.duration_left, row.text_top, row.duration_right, row.text_bottom),
                                &s_brush,
                            );
                            if row.bar_width > 4.0 {
                                draw_bar(
                                    dc,
                                    row.bar_left,
                                    row.bar_top,
                                    row.bar_width,
                                    row.bar_height,
                                    row.bar_height * 0.5,
                                    *progress,
                                    1.5,
                                    &tr_brush,
                                    accent_rgb,
                                    0.94,
                                )?;
                            }
                        } else if has_timeline_row && hint.timeline_status.is_live() {
                            let time_top = (height_dips - 13.0).max(top_band_h);
                            let time_bottom = (height_dips - 1.5).max(time_top + 10.0);
                            let dot_cy = (time_top + time_bottom) * 0.5;
                            let live_b = dc.CreateSolidColorBrush(
                                &color_rgba(pal.danger.0, pal.danger.1, pal.danger.2, 0.95),
                                None,
                            )?;
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { X: 11.0, Y: dot_cy },
                                    radiusX: 2.5,
                                    radiusY: 2.5,
                                },
                                &live_b,
                            );
                            draw_text(
                                position_text,
                                &fmt_9_l,
                                rect(17.0, time_top, width_dips - 8.0, time_bottom),
                                &s_brush,
                            );
                        }

                        // 3 sub-buttons: 0=Prev, 1=Play/Pause (dynamic glyph), 2=Next
                        let play_glyph = if hint.playing { "\u{E769}" } else { "\u{E768}" };
                        if is_bare {
                            let side_sz = 26.0_f32.min(top_band_h - 2.0).max(18.0);
                            let play_sz = 28.0_f32.min(top_band_h - 1.0).max(20.0);
                            let gap = 5.0_f32;
                            let total_w = side_sz + gap + play_sz + gap + side_sz;
                            let x0 = (width_dips - total_w - 4.0).max(info_l + 24.0);
                            let btns = [
                                (x0, side_sz, "\u{E892}", false),
                                (x0 + side_sz + gap, play_sz, play_glyph, true),
                                (x0 + side_sz + gap + play_sz + gap, side_sz, "\u{E893}", false),
                            ];
                            for (i, (bx, sz, glyph, is_play)) in btns.into_iter().enumerate() {
                                let by_btn = ((top_band_h - sz) * 0.5).max(1.0);
                                let brc = rect(bx, by_btn, bx + sz, by_btn + sz);
                                let rr = D2D1_ROUNDED_RECT {
                                    rect: brc,
                                    radiusX: sz * 0.5,
                                    radiusY: sz * 0.5,
                                };
                                let hovered = active_sub == Some(i as u8);
                                if is_play {
                                    let fill = dc.CreateSolidColorBrush(
                                        &color_rgba(
                                            accent_rgb.0,
                                            accent_rgb.1,
                                            accent_rgb.2,
                                            if hovered { 1.0 } else { 0.90 },
                                        ),
                                        None,
                                    )?;
                                    dc.FillRoundedRectangle(&rr, &fill);
                                    let glyph_rc = if !hint.playing {
                                        rect(brc.left + 1.0, brc.top, brc.right + 1.0, brc.bottom)
                                    } else {
                                        brc
                                    };
                                    draw_glyph(glyph, glyph_rc, 12.0, (0xff, 0xff, 0xff), 0.98)?;
                                } else {
                                    let alpha = match (hovered, is_dark) {
                                        (true, true) => 0.18,
                                        (true, false) => 0.12,
                                        (false, true) => 0.08,
                                        (false, false) => 0.06,
                                    };
                                    let fill = dc.CreateSolidColorBrush(
                                        &if is_dark {
                                            color_rgba(0xff, 0xff, 0xff, alpha)
                                        } else {
                                            color_rgba(0x00, 0x00, 0x00, alpha)
                                        },
                                        None,
                                    )?;
                                    dc.FillRoundedRectangle(&rr, &fill);
                                    draw_glyph(glyph, brc, 11.0, pal.text_primary, 0.92)?;
                                }
                            }
                        } else {
                            let btns: [(f32, f32, &str, bool); 3] = [
                                (controls_l, 25.0, "\u{E892}", false),
                                (controls_l + 27.0, 27.0, play_glyph, true),
                                (controls_l + 56.0, 25.0, "\u{E893}", false),
                            ];
                            for (i, (bx, bw, glyph, has_base_bg)) in btns.iter().enumerate() {
                                let control_h = bh.min(top_band_h.max(16.0));
                                let control_y = ((top_band_h - control_h) * 0.5).max(2.0);
                                let brc = rect(*bx, control_y, bx + bw, control_y + control_h);
                                let rr = D2D1_ROUNDED_RECT { rect: brc, radiusX: 7.0, radiusY: 7.0 };
                                if i == 1 && hint.playing {
                                    let accent_fill = dc.CreateSolidColorBrush(
                                        &color_rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 0.22),
                                        None,
                                    )?;
                                    dc.FillRoundedRectangle(&rr, &accent_fill);
                                } else if active_sub == Some(i as u8) {
                                    let hb = dc.CreateSolidColorBrush(
                                        &if is_dark { color_rgba(0xff, 0xff, 0xff, 0.16) } else { color_rgba(0x00, 0x00, 0x00, 0.11) },
                                        None,
                                    )?;
                                    dc.FillRoundedRectangle(&rr, &hb);
                                } else if *has_base_bg {
                                    dc.FillRoundedRectangle(&rr, &surf_sel_b);
                                }
                                let glyph_col = if i == 1 && hint.playing {
                                    accent_rgb
                                } else {
                                    pal.text_primary
                                };
                                draw_glyph(glyph, brc, if i == 1 { 12.0 } else { 10.5 }, glyph_col, 0.95)?;
                            }
                        }
                    }
                }
                WidgetChipSpec::Audio { volume, muted } => {
                    draw_card(border_rgb)?;
                    let silent = *muted || *volume == 0;
                    let glyph = if silent { "\u{E74F}" } else if *volume < 50 { "\u{E993}" } else { "\u{E995}" };
                    let icon_col = if *muted { pal.danger } else if *volume == 0 { pal.text_secondary } else { pal.text_primary };
                    let pad_l = if width_dips < 74.0 { 7.0 } else { 10.0 };
                    draw_glyph(glyph, rect(pad_l, cy - 9.0, pad_l + 16.0, cy + 7.0), 15.0, icon_col, 0.96)?;
                    let txt = crate::widgets::format_percent(*volume);
                    draw_text(
                        &txt,
                        if width_dips < 74.0 { &fmt_11_b_l } else { &fmt_12_b_l },
                        rect(pad_l + 20.0, 0.0, width_dips - 6.0, height_dips - 3.0),
                        if silent { &s_brush } else { &p_brush },
                    );
                    // The audio chip shows the speaker glyph and percentage only; no meter bar.
                }
                WidgetChipSpec::Brightness {
                    percent,
                    monitor_count,
                    linked,
                    show_percent,
                } => {
                    draw_card(border_rgb)?;
                    let supported = percent.is_some();
                    let warm_sun = if is_dark {
                        (0xe3, 0xa3, 0x36)
                    } else {
                        (0xc2, 0x84, 0x1a)
                    };
                    let icon_col = if !supported {
                        pal.text_secondary
                    } else if *linked && *monitor_count > 1 {
                        pal.widget_accent
                    } else {
                        warm_sun
                    };
                    if *show_percent {
                        let pad = if width_dips < 80.0 { 8.0 } else { 10.0 };
                        draw_glyph(
                            "\u{E706}",
                            rect(pad, cy - 8.5, pad + 16.0, cy + 8.5),
                            15.0,
                            icon_col,
                            0.96,
                        )?;
                        let txt = percent.map_or_else(
                            || "—".to_owned(),
                            |p| crate::widgets::format_percent(u32::from(p)),
                        );
                        let pct_fmt = if width_dips < 80.0 {
                            &fmt_11_b_r
                        } else {
                            &fmt_11_l
                        };
                        let pct_w = measure_text_w(&txt, pct_fmt).clamp(24.0, 38.0);
                        let right = width_dips - pad;
                        let pct_l = (right - pct_w - 2.0).max(pad + 20.0);
                        let bar_l = pad + 22.0;
                        let bar_r = pct_l - 7.0;
                        if bar_r - bar_l >= 20.0 {
                            let ratio = percent.map_or(0.0, |p| f32::from(p) / 100.0);
                            draw_bar(
                                dc,
                                bar_l,
                                (cy - 2.5).round(),
                                bar_r - bar_l,
                                5.0,
                                2.5,
                                ratio,
                                2.0,
                                &tr_brush,
                                if supported { warm_sun } else { pal.text_secondary },
                                0.96,
                            )?;
                            draw_text(
                                &txt,
                                pct_fmt,
                                rect(pct_l, 0.0, right, height_dips),
                                &s_brush,
                            );
                        } else {
                            draw_text(
                                &txt,
                                if width_dips < 74.0 { &fmt_11_b_l } else { &fmt_12_b_l },
                                rect(pad + 20.0, 0.0, width_dips - 6.0, height_dips - 3.0),
                                if supported { &p_brush } else { &s_brush },
                            );
                        }
                    } else {
                        draw_glyph(
                            "\u{E706}",
                            rect(0.0, cy - 8.5, width_dips, cy + 8.5),
                            16.0,
                            icon_col,
                            0.96,
                        )?;
                    }
                }
                WidgetChipSpec::Screenshot {
                    region_label,
                    window_label,
                    fullscreen_label,
                } => {
                    draw_card(border_rgb)?;
                    let pad = 8.0_f32;
                    let show_labels = width_dips >= 180.0;
                    if show_labels {
                        // Left-aligned crop icon + 3 compact mode trigger buttons (Bölge / Pencere / Tam ekran).
                        let icon_x = pad + 8.0;
                        draw_chip_icon(
                            self,
                            &self.d2d_factory,
                            dc,
                            &WidgetIcon::Glyph(0xE7A8),
                            icon_x,
                            cy,
                            13.5,
                            pal.text_secondary,
                        )?;
                        let tools_l = pad + 22.0;
                        let gap = 4.0_f32;
                        let avail_w = (width_dips - tools_l - pad - gap * 2.0).max(36.0);
                        let btn_w = avail_w / 3.0;
                        let btn_h = 26.0_f32.min((height_dips - 8.0).max(16.0));
                        let top = cy - btn_h * 0.5;
                        let bot = cy + btn_h * 0.5;
                        let rest_bg = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.06)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.05)
                        };
                        let hover_bg = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.14)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.10)
                        };
                        let rest_b = dc.CreateSolidColorBrush(&rest_bg, None)?;
                        let hover_b = dc.CreateSolidColorBrush(&hover_bg, None)?;
                        let labels = [
                            region_label.as_str(),
                            window_label.as_str(),
                            fullscreen_label.as_str(),
                        ];
                        for (i, label) in labels.iter().enumerate() {
                            let x0 = tools_l + i as f32 * (btn_w + gap);
                            let x1 = x0 + btn_w;
                            let pill = D2D1_ROUNDED_RECT {
                                rect: rect(x0, top, x1, bot),
                                radiusX: btn_h * 0.5,
                                radiusY: btn_h * 0.5,
                            };
                            let hovered = active_sub == Some(i as u8);
                            dc.FillRoundedRectangle(&pill, if hovered { &hover_b } else { &rest_b });
                            draw_text(
                                label,
                                &fmt_10_c,
                                rect(x0 + 3.0, top, x1 - 3.0, bot),
                                if hovered { &p_brush } else { &s_brush },
                            );
                        }
                    } else {
                        let gap = 4.0_f32;
                        let inner_w = (width_dips - pad * 2.0 - gap * 2.0).max(24.0);
                        let btn_w = inner_w / 3.0;
                        let btn_h = 28.0_f32.min((height_dips - 8.0).max(16.0));
                        let top = cy - btn_h * 0.5;
                        let bot = cy + btn_h * 0.5;
                        let buttons = [
                            (WidgetIcon::Glyph(0xE7A8), pal.text_primary),
                            (WidgetIcon::Glyph(0xE737), pal.text_primary),
                            (WidgetIcon::Glyph(0xE7F4), pal.text_primary),
                        ];
                        let hover_bg = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.14)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.09)
                        };
                        let hover_b = dc.CreateSolidColorBrush(&hover_bg, None)?;
                        for (i, (icon, rgb)) in buttons.iter().enumerate() {
                            let x0 = pad + i as f32 * (btn_w + gap);
                            let x1 = x0 + btn_w;
                            if active_sub == Some(i as u8) {
                                let pill = D2D1_ROUNDED_RECT {
                                    rect: rect(x0, top, x1, bot),
                                    radiusX: 8.0,
                                    radiusY: 8.0,
                                };
                                dc.FillRoundedRectangle(&pill, &hover_b);
                            }
                            draw_chip_icon(
                                self,
                                &self.d2d_factory,
                                dc,
                                icon,
                                (x0 + x1) * 0.5,
                                cy,
                                (height_dips * 0.34).clamp(12.5, 14.5),
                                *rgb,
                            )?;
                        }
                    }
                }
                WidgetChipSpec::QuickSettings { pills } => {
                    draw_card(border_rgb)?;
                    // One segmented surface groups both split radio controls with the
                    // Night light and flyout buttons, matching the Quick Toggles card.
                    let layout = crate::dock::layout::quick_settings_layout(width_dips);
                    let scale = layout.scale;
                    let zones = layout.zones;
                    // Ink of an active split control: the accent pushed towards white
                    // (dark) or black (light), so the icon stands out of its
                    // accent-tinted pill instead of sinking into it.
                    let accent_rgba =
                        crate::design::tokens::Rgba::from_rgb(pal.accent.0, pal.accent.1, pal.accent.2);
                    let active_ink = if is_dark {
                        accent_rgba.lighten(0.55)
                    } else {
                        accent_rgba.darken(0.30)
                    };
                    let active_ink = (active_ink.r, active_ink.g, active_ink.b);
                    let sz = (32.0 * scale).min((height_dips - 10.0).max(0.0));
                    let side = sz * 0.5;
                    // No inner container surface: the QS chip paints its pills
                    // directly on the card, like every other widget chip.
                    // (A tinted container + edge used to sit as a second,
                    // slightly greyer background over the card.)

                    for i in 0..2usize {
                        let (x0, split_x) = zones[i * 2];
                        let (_, x1) = zones[i * 2 + 1];
                        let active = pills.get(i).is_some_and(|(_, active)| *active);
                        let icon_hover = active_sub == Some(if i == 0 { 0 } else { 2 });
                        let chev_hover = active_sub == Some(if i == 0 { 1 } else { 3 });
                        let accent =
                            color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 1.0);

                        let split_rect = D2D1_ROUNDED_RECT {
                            rect: rect(x0, cy - side, x1, cy + side),
                            radiusX: 10.0 * scale,
                            radiusY: 10.0 * scale,
                        };
                        if active {
                            let fill = color_rgba(
                                pal.accent.0,
                                pal.accent.1,
                                pal.accent.2,
                                if is_dark { 0.24 } else { 0.14 },
                            );
                            dc.FillRoundedRectangle(
                                &split_rect,
                                &dc.CreateSolidColorBrush(&fill, None)?,
                            );
                            dc.DrawRoundedRectangle(
                                &split_rect,
                                &dc.CreateSolidColorBrush(&accent, None)?,
                                1.2 * scale,
                                None,
                            );
                        } else if icon_hover || chev_hover {
                            let (hx0, hx1) = if icon_hover {
                                (x0, split_x)
                            } else {
                                (split_x, x1)
                            };
                            let hb = dc.CreateSolidColorBrush(
                                &if is_dark {
                                    color_rgba(0xff, 0xff, 0xff, 0.12)
                                } else {
                                    color_rgba(0x00, 0x00, 0x00, 0.08)
                                },
                                None,
                            )?;
                            dc.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: rect(
                                        hx0 + scale,
                                        cy - side + scale,
                                        hx1 - scale,
                                        cy + side - scale,
                                    ),
                                    radiusX: 9.0 * scale,
                                    radiusY: 9.0 * scale,
                                },
                                &hb,
                            );
                        }
                        let sep = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, if active { 0.22 } else { 0.10 })
                        } else {
                            color_rgba(0x00, 0x00, 0x00, if active { 0.18 } else { 0.08 })
                        };
                        let sep_b = dc.CreateSolidColorBrush(&sep, None)?;
                        dc.DrawLine(
                            Vector2 {
                                X: split_x,
                                Y: cy - side + 6.0 * scale,
                            },
                            Vector2 {
                                X: split_x,
                                Y: cy + side - 6.0 * scale,
                            },
                            &sep_b,
                            scale,
                            None,
                        );

                        let center = (x0 + split_x) * 0.5;
                        let icon_color = if active {
                            color_rgba(active_ink.0, active_ink.1, active_ink.2, 1.0)
                        } else if is_dark {
                            color_rgba(
                                pal.text_primary.0,
                                pal.text_primary.1,
                                pal.text_primary.2,
                                if icon_hover { 0.82 } else { 0.50 },
                            )
                        } else {
                            color_rgba(0x18, 0x18, 0x1b, if icon_hover { 0.82 } else { 0.50 })
                        };
                        let ib = dc.CreateSolidColorBrush(&icon_color, None)?;
                        if i == 0 {
                            let oy = cy + 4.8 * scale;
                            let (a0, a1) = (
                                -std::f32::consts::FRAC_PI_4 * 3.0,
                                -std::f32::consts::FRAC_PI_4,
                            );
                            for rad in [3.5_f32, 6.5_f32, 9.5_f32] {
                                let rad = rad * scale;
                                let path = self.d2d_factory.CreatePathGeometry()?;
                                let sink = path.Open()?;
                                sink.BeginFigure(
                                    Vector2 {
                                        X: center + a0.cos() * rad,
                                        Y: oy + a0.sin() * rad,
                                    },
                                    D2D1_FIGURE_BEGIN_HOLLOW,
                                );
                                sink.AddArc(&D2D1_ARC_SEGMENT {
                                    point: Vector2 {
                                        X: center + a1.cos() * rad,
                                        Y: oy + a1.sin() * rad,
                                    },
                                    size: D2D_SIZE_F {
                                        width: rad,
                                        height: rad,
                                    },
                                    rotationAngle: 0.0,
                                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                    arcSize: D2D1_ARC_SIZE_SMALL,
                                });
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                sink.Close()?;
                                dc.DrawGeometry(&path, &ib, 1.55 * scale, Some(&stroke));
                            }
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 { X: center, Y: oy },
                                    radiusX: 1.05 * scale,
                                    radiusY: 1.05 * scale,
                                },
                                &ib,
                            );
                        } else {
                            let pt = |x: f32, y: f32| {
                                Vector2 {
                                    X: center + (x - 12.0) * 0.58 * scale,
                                    Y: cy + (y - 12.0) * 0.58 * scale,
                                }
                            };
                            let path = self.d2d_factory.CreatePathGeometry()?;
                            let sink = path.Open()?;
                            sink.BeginFigure(pt(7.0, 7.0), D2D1_FIGURE_BEGIN_HOLLOW);
                            for (px, py) in
                                [(17.0, 17.0), (12.0, 22.0), (12.0, 2.0), (17.0, 7.0), (7.0, 17.0)]
                            {
                                sink.AddLine(pt(px, py));
                            }
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            sink.Close()?;
                            dc.DrawGeometry(&path, &ib, 1.55 * scale, Some(&stroke));
                        }
                        let chev_color = if chev_hover {
                            pal.text_primary
                        } else if active {
                            active_ink
                        } else {
                            pal.text_secondary
                        };
                        draw_glyph(
                            "\u{E76C}",
                            rect(split_x, cy - side, x1, cy + side),
                            9.5 * scale,
                            chev_color,
                            0.92,
                        )?;
                    }

                    let (night_left, night_right) = zones[4];
                    let night_center = (night_left + night_right) * 0.5;
                    let hov = active_sub == Some(4);
                    let active = pills.get(2).is_some_and(|(_, active)| *active);
                    let r = (night_right - night_left) * 0.5;
                    let ell = D2D1_ELLIPSE {
                        point: Vector2 {
                            X: night_center,
                            Y: cy,
                        },
                        radiusX: r,
                        radiusY: r,
                    };
                    let circle_base = if is_dark {
                        color_rgba(0xff, 0xff, 0xff, 0.05)
                    } else {
                        color_rgba(0x00, 0x00, 0x00, 0.04)
                    };
                    dc.FillEllipse(&ell, &dc.CreateSolidColorBrush(&circle_base, None)?);
                    if active {
                        let fill = color_rgba(
                            pal.warning.0,
                            pal.warning.1,
                            pal.warning.2,
                            if is_dark { 0.18 } else { 0.15 },
                        );
                        let fb = dc.CreateSolidColorBrush(&fill, None)?;
                        dc.FillEllipse(&ell, &fb);
                    } else if hov {
                        let fill = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.08)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.06)
                        };
                        let hb = dc.CreateSolidColorBrush(&fill, None)?;
                        dc.FillEllipse(&ell, &hb);
                    }
                    let moon_color = if active {
                        if is_dark {
                            color_rgba(0xfc, 0xd3, 0x4d, 0.98)
                        } else {
                            color_rgba(0xb4, 0x53, 0x09, 0.98)
                        }
                    } else if is_dark {
                        color_rgba(
                            pal.text_primary.0,
                            pal.text_primary.1,
                            pal.text_primary.2,
                            if hov { 0.78 } else { 0.36 },
                        )
                    } else {
                        color_rgba(0x18, 0x18, 0x1b, if hov { 0.78 } else { 0.36 })
                    };
                    let ib = dc.CreateSolidColorBrush(&moon_color, None)?;
                    let sc = 0.60 * scale;
                    let pt = |x: f32, y: f32| {
                        Vector2 {
                            X: night_center + (x - 12.0) * sc,
                            Y: cy + (y - 12.0) * sc,
                        }
                    };
                    let rad = 8.5 * sc;
                    let path = self.d2d_factory.CreatePathGeometry()?;
                    let sink = path.Open()?;
                    sink.BeginFigure(
                        pt(20.2, 14.4),
                        if active {
                            windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED
                        } else {
                            D2D1_FIGURE_BEGIN_HOLLOW
                        },
                    );
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(9.6, 3.8),
                        size: D2D_SIZE_F {
                            width: rad,
                            height: rad,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(20.2, 14.4),
                        size: D2D_SIZE_F {
                            width: rad,
                            height: rad,
                        },
                        rotationAngle: 0.0,
                        sweepDirection:
                            windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_LARGE,
                    });
                    sink.EndFigure(
                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED,
                    );
                    sink.Close()?;
                    if active {
                        dc.FillGeometry(&path, &ib, None);
                    } else {
                        dc.DrawGeometry(&path, &ib, 1.55 * scale, Some(&stroke));
                    }

                    let (up_left, up_right) = zones[5];
                    let up_center = (up_left + up_right) * 0.5;
                    let up_radius = (up_right - up_left) * 0.5;
                    let up_hover = active_sub == Some(5);
                    let up_ell = D2D1_ELLIPSE {
                        point: Vector2 {
                            X: up_center,
                            Y: cy,
                        },
                        radiusX: up_radius,
                        radiusY: up_radius,
                    };
                    let up_base = if is_dark {
                        color_rgba(0xff, 0xff, 0xff, 0.05)
                    } else {
                        color_rgba(0x00, 0x00, 0x00, 0.04)
                    };
                    dc.FillEllipse(&up_ell, &dc.CreateSolidColorBrush(&up_base, None)?);
                    if up_hover {
                        let ub = dc.CreateSolidColorBrush(
                            &if is_dark {
                                color_rgba(0xff, 0xff, 0xff, 0.12)
                            } else {
                                color_rgba(0x00, 0x00, 0x00, 0.07)
                            },
                            None,
                        )?;
                        dc.FillEllipse(&up_ell, &ub);
                    }
                    draw_glyph(
                        "\u{E70E}",
                        rect(
                            up_left,
                            cy - side,
                            up_right,
                            cy + side,
                        ),
                        9.5 * scale,
                        if up_hover {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        },
                        0.92,
                    )?;
                }
                WidgetChipSpec::Prayer {
                    available,
                    period,
                    next_name,
                    next_time,
                    countdown,
                    city,
                    status,
                } => {
                    let ink = surface_ink.unwrap_or(SurfaceAtmosphere::ink(dark_sky));
                    let ink_brush = dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, 1.0), None)?;
                    let pal6 = atmosphere.map(|(_, sky)| sky);
                    if !*available {
                        // Neutral standard chrome: status line (CTA, fetching, failure).
                        let line = status.as_deref().unwrap_or("");
                        if !line.is_empty() {
                            let txt_w = measure_text_w(line, &fmt_11_l);
                            let sx = ((width_dips - txt_w) * 0.5)
                                .max(8.0)
                                .min((width_dips - txt_w - 8.0).max(8.0));
                            draw_text(
                                line,
                                &fmt_11_l,
                                rect(sx, 0.0, width_dips - 4.0, height_dips),
                                &ink_brush,
                            );
                        }
                    } else {
                        // Leading 14 DIP crescent tinted with the period accent
                        // (opaque foreground ink in Forced Colors; neutral secondary ink otherwise).
                        let crescent_col = if forced_colors {
                            ink
                        } else {
                            pal6.as_ref().map_or(pal.text_secondary, |p| p.accent)
                        };
                        let crescent_a = if forced_colors {
                            1.0
                        } else if pal6.is_some() {
                            if dark_sky { 0.92 } else { 0.78 }
                        } else {
                            0.80
                        };
                        draw_chip_crescent(
                            &self.d2d_factory,
                            dc,
                            15.0,
                            cy,
                            7.0,
                            crescent_col,
                            crescent_a,
                        )?;
                        // Reserve trailing breathing room for the micro-celestial motif.
                        let has_motif =
                            pal6.is_some() && width_dips >= 120.0 && chrome != ChipChrome::Bare;
                        let text_l = 28.0;
                        let text_r = if has_motif {
                            (width_dips - 26.0).max(40.0)
                        } else {
                            width_dips - 8.0
                        };
                        let avail_w = (text_r - text_l).max(0.0);
                        let time_w = measure_text_w(next_time, &fmt_11_b_l).max(0.0);
                        let sep_w = measure_text_w(" · ", &fmt_11_b_l).max(4.0);
                        let two_lines_fit = height_dips >= 28.0;
                        if width_dips < 120.0 || avail_w < time_w + 18.0 {
                            // Compact (or insufficient horizontal space): one bold time line, centered.
                            let compact_w = measure_text_w(next_time, &fmt_13_b_l).max(0.0);
                            let tx = (text_l + ((avail_w - compact_w) * 0.5)).max(text_l);
                            draw_text(
                                next_time,
                                &fmt_13_b_l,
                                rect(tx, 0.0, text_r, height_dips),
                                &ink_brush,
                            );
                        } else {
                            // Full / Strip / Paged: reserve measured time first, ellipsize name,
                            // drop countdown if two measured lines exceed the chip height.
                            let mid = height_dips * 0.5;
                            let primary_top = if two_lines_fit {
                                (mid - 12.0).max(1.0)
                            } else {
                                0.0
                            };
                            let primary_bot = if two_lines_fit {
                                mid + 1.5
                            } else {
                                height_dips
                            };
                            let name_w = measure_text_w(next_name, &fmt_11_b_l).max(0.0);
                            if name_w + sep_w + time_w <= avail_w {
                                let summary = format!("{next_name} · {next_time}");
                                draw_text(
                                    &summary,
                                    &fmt_11_b_l,
                                    rect(text_l, primary_top, text_r, primary_bot),
                                    &ink_brush,
                                );
                            } else {
                                let name_r = (text_r - time_w - 6.0).max(text_l + 12.0);
                                draw_text(
                                    next_name,
                                    &fmt_11_b_l,
                                    rect(text_l, primary_top, name_r, primary_bot),
                                    &ink_brush,
                                );
                                draw_text(
                                    next_time,
                                    &fmt_11_b_l,
                                    rect((text_r - time_w).max(name_r + 2.0), primary_top, text_r, primary_bot),
                                    &ink_brush,
                                );
                            }
                            if two_lines_fit {
                                if let Some(cd) = countdown.as_deref() {
                                    draw_text(
                                        cd,
                                        &fmt_10_l,
                                        rect(
                                            text_l,
                                            mid + 0.5,
                                            text_r,
                                            (mid + 12.5).min(height_dips - 2.0),
                                        ),
                                        &ink_brush,
                                    );
                                } else if !city.is_empty() {
                                    draw_text(
                                        city,
                                        &fmt_10_l,
                                        rect(
                                            text_l,
                                            mid + 0.5,
                                            text_r,
                                            (mid + 12.5).min(height_dips - 2.0),
                                        ),
                                        &ink_brush,
                                    );
                                }
                            }
                        }
                        // Trailing micro-celestial motif (Full density, dock chrome only):
                        // a static miniature of the period's sky in the trailing pocket.
                        if has_motif
                            && let Some(pal6) = pal6.as_ref()
                            && let Some(period) = period
                        {
                            dc.PushAxisAlignedClip(
                                &rect(0.0, 0.0, width_dips, height_dips),
                                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            let motif_res = draw_atmosphere_motif(
                                &self.d2d_factory,
                                dc,
                                width_dips - 18.0,
                                height_dips * 0.5,
                                SurfaceAtmosphere::Prayer(*period),
                                *pal6,
                                dark_sky,
                                0.22,
                            );
                            dc.PopAxisAlignedClip();
                            motif_res?;
                        }
                    }
                }
                WidgetChipSpec::Markets {
                    available,
                    trend,
                    symbol,
                    price,
                    delta,
                    status,
                } => {
                    use crate::widgets::telemetry::MarketTrend;
                    draw_card(border_rgb)?;
                    let logo_kind = if design::brand_paths::crypto_brand_path(symbol).is_some() {
                        FinanceLogoKind::Crypto(symbol, None)
                    } else if design::brand_paths::stock_brand_path(symbol).is_some() {
                        FinanceLogoKind::Stock(symbol, None)
                    } else {
                        FinanceLogoKind::Currency(symbol)
                    };
                    let price_opt = (*available && !price.is_empty()).then_some(price.as_str());
                    let delta_opt = (*available && !delta.is_empty()).then_some(delta.as_str());
                    let positive = matches!(trend, MarketTrend::Bullish)
                        || delta.trim_start().starts_with('+');
                    draw_finance_chip(
                        logo_kind,
                        symbol,
                        price_opt,
                        delta_opt,
                        positive,
                        false,
                        status.as_deref().unwrap_or("—"),
                    )?;
                }
                WidgetChipSpec::Twitch { live: Some(pill), .. } => {
                    self.paint_live_channel_pill(dc, crate::widgets::LivePlatform::Twitch, pill,
                        width_dips, height_dips, dark_sky)?;
                }
                WidgetChipSpec::Twitch {
                    live_count,
                    configured,
                    label,
                    ..
                } => {
                    let ink = surface_ink.unwrap_or(SurfaceAtmosphere::ink(dark_sky));
                    let ink_brush =
                        dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, 1.0), None)?;
                    let sky_pal = atmosphere.map(|(_, palette)| palette);
                    let live = *configured && *live_count > 0;
                    let icon_col = if live {
                        sky_pal.map_or((0xc0, 0x84, 0xfc), |palette| palette.accent)
                    } else {
                        pal.text_secondary
                    };
                    let avail_w = (width_dips - 36.0).max(24.0);
                    let label_fmt = if measure_text_w(label, &fmt_15_b_l) <= avail_w {
                        &fmt_15_b_l
                    } else if measure_text_w(label, &fmt_13_b_l) <= avail_w {
                        &fmt_13_b_l
                    } else {
                        &fmt_11_b_l
                    };
                    let count_w = measure_text_w(label, label_fmt);
                    let width_dips = reserve_motif(30.0 + count_w)?;
                    draw_brand("twitch", rect(9.0, cy - 7.5, 24.0, cy + 7.5), icon_col)?;
                    draw_text(
                        label,
                        label_fmt,
                        rect(30.0, 0.0, width_dips - 6.0, height_dips),
                        &ink_brush,
                    );
                }
                WidgetChipSpec::Kick { live: Some(pill), .. } => {
                    self.paint_live_channel_pill(dc, crate::widgets::LivePlatform::Kick, pill,
                        width_dips, height_dips, dark_sky)?;
                }
                WidgetChipSpec::Kick {
                    live_count,
                    configured,
                    channel_count,
                    primary_viewers,
                    primary_followers,
                    ..
                } => {
                    let ink = surface_ink.unwrap_or(SurfaceAtmosphere::ink(dark_sky));
                    let ink_brush =
                        dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, 1.0), None)?;
                    let sky_pal = atmosphere.map(|(_, palette)| palette);
                    let live = *configured && *live_count > 0;
                    let icon_col = if live {
                        sky_pal.map_or(
                            if dark_sky {
                                (0x53, 0xfc, 0x18)
                            } else {
                                (0x15, 0x80, 0x3d)
                            },
                            |palette| palette.accent,
                        )
                    } else {
                        pal.text_secondary
                    };
                    let count_text = crate::widgets::kick_chip_label(
                        *configured,
                        *live_count,
                        *channel_count,
                        *primary_viewers,
                        *primary_followers,
                    );
                    let count_w = measure_text_w(&count_text, &fmt_15_b_l);
                    let width_dips = reserve_motif(27.0 + count_w)?;
                    draw_brand("kick", rect(9.0, cy - 7.5, 24.0, cy + 7.5), icon_col)?;
                    draw_text(
                        &count_text,
                        &fmt_15_b_l,
                        rect(30.0, 0.0, width_dips - 6.0, height_dips),
                        &ink_brush,
                    );
                }
                WidgetChipSpec::Keyboard { code, display_name } => {
                    draw_card(border_rgb)?;
                    if width_dips >= 110.0 && !display_name.is_empty() {
                        // Left-aligned keyboard icon + subtle rounded code chip (`TR-Q`) + layout name (`Türkçe Q`).
                        let icon_x = 16.0_f32;
                        draw_chip_icon(
                            self,
                            &self.d2d_factory,
                            dc,
                            &WidgetIcon::Glyph(0xE765),
                            icon_x,
                            cy,
                            13.5,
                            pal.text_secondary,
                        )?;
                        let chip_w = (code.chars().count() as f32 * 7.0 + 14.0).clamp(32.0, 56.0);
                        let chip_h = 20.0_f32;
                        let chip_l = 29.0_f32;
                        let chip_r = (chip_l + chip_w).min(width_dips - 8.0);
                        let chip_bg = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.10)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.08)
                        };
                        let chip_b = dc.CreateSolidColorBrush(&chip_bg, None)?;
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(chip_l, cy - chip_h * 0.5, chip_r, cy + chip_h * 0.5),
                                radiusX: chip_h * 0.5,
                                radiusY: chip_h * 0.5,
                            },
                            &chip_b,
                        );
                        draw_text(
                            code,
                            &fmt_10_b_c,
                            rect(chip_l, cy - chip_h * 0.5, chip_r, cy + chip_h * 0.5),
                            &p_brush,
                        );
                        let name_l = chip_r + 7.0;
                        if width_dips - name_l >= 24.0 {
                            draw_text(
                                display_name,
                                &fmt_11_l,
                                rect(name_l, 0.0, width_dips - 8.0, height_dips),
                                &s_brush,
                            );
                        }
                    } else {
                        draw_text(
                            code,
                            &fmt_11_b_c,
                            rect(0.0, 0.0, width_dips, height_dips),
                            &p_brush,
                        );
                    }
                }
                WidgetChipSpec::Email {
                    provider,
                    address,
                    unread_count,
                    signed_out,
                    sign_in_label,
                    settings_label,
                } => {
                    draw_card(border_rgb)?;
                    let icon_x = 18.0_f32;
                    if *signed_out {
                        let warn_rgb = if is_dark {
                            (0xe3, 0x9a, 0x6c)
                        } else {
                            (0xb4, 0x58, 0x2a)
                        };
                        draw_email_provider_mark(
                            dc,
                            icon_x,
                            cy,
                            16.0,
                            crate::widgets::telemetry::EmailProvider::Generic,
                            warn_rgb,
                        )?;
                        let link_w = measure_text_w(settings_label, &fmt_11_b_r) + 2.0;
                        let link_l = width_dips - 10.0 - link_w;
                        let show_link = 32.0 + measure_text_w(sign_in_label, &fmt_11_l) + 8.0 <= link_l;
                        let accent_b = dc.CreateSolidColorBrush(
                            &color_rgba(
                                pal.widget_accent.0,
                                pal.widget_accent.1,
                                pal.widget_accent.2,
                                0.98,
                            ),
                            None,
                        )?;
                        draw_text(
                            sign_in_label,
                            &fmt_11_l,
                            rect(32.0, 0.0, if show_link { link_l - 6.0 } else { width_dips - 8.0 }, height_dips),
                            &s_brush,
                        );
                        if show_link {
                            draw_text(
                                settings_label,
                                &fmt_11_b_r,
                                rect(link_l, 0.0, width_dips - 10.0, height_dips),
                                &accent_b,
                            );
                        }
                    } else {
                        draw_email_provider_mark(
                            dc,
                            icon_x,
                            cy,
                            16.0,
                            *provider,
                            pal.text_secondary,
                        )?;
                        let badge_txt = email_count_label(*unread_count);
                        let badge_w = (measure_text_w(&badge_txt, &fmt_10_b_c) + 12.0).max(20.0);
                        let badge_h = 18.0_f32;
                        let badge_r = width_dips - 10.0;
                        let badge_l = (badge_r - badge_w).max(34.0);
                        let (bg_rgba, txt_brush) = if unread_count.is_some_and(|n| n > 0) {
                            (
                                color_rgba(
                                    pal.widget_accent.0,
                                    pal.widget_accent.1,
                                    pal.widget_accent.2,
                                    0.98,
                                ),
                                dc.CreateSolidColorBrush(
                                    &color_rgba(0xff, 0xff, 0xff, 0.98),
                                    None,
                                )?,
                            )
                        } else {
                            (
                                if is_dark {
                                    color_rgba(0xff, 0xff, 0xff, 0.10)
                                } else {
                                    color_rgba(0x00, 0x00, 0x00, 0.08)
                                },
                                dc.CreateSolidColorBrush(
                                    &color_rgba(
                                        pal.text_secondary.0,
                                        pal.text_secondary.1,
                                        pal.text_secondary.2,
                                        0.90,
                                    ),
                                    None,
                                )?,
                            )
                        };
                        let badge_b = dc.CreateSolidColorBrush(&bg_rgba, None)?;
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(
                                    badge_l,
                                    cy - badge_h * 0.5,
                                    badge_r,
                                    cy + badge_h * 0.5,
                                ),
                                radiusX: badge_h * 0.5,
                                radiusY: badge_h * 0.5,
                            },
                            &badge_b,
                        );
                        draw_text(
                            &badge_txt,
                            &fmt_10_b_c,
                            rect(badge_l, cy - badge_h * 0.5, badge_r, cy + badge_h * 0.5),
                            &txt_brush,
                        );
                        draw_text(
                            address,
                            &fmt_11_l,
                            rect(32.0, 0.0, (badge_l - 8.0).max(34.0), height_dips),
                            &s_brush,
                        );
                    }
                }
                WidgetChipSpec::Todo {
                    active_task,
                    remaining_label,
                    has_remaining,
                } => {
                    draw_card(border_rgb)?;
                    // Left-aligned rounded checkbox icon + active task title + muted remaining chip (`3 kalan`).
                    let icon_x = 16.0_f32;
                    draw_chip_icon(
                        self,
                        &self.d2d_factory,
                        dc,
                        &WidgetIcon::Glyph(0xE73A),
                        icon_x,
                        cy,
                        13.5,
                        pal.text_secondary,
                    )?;
                    let badge = todo_badge_bounds(
                        width_dips,
                        *has_remaining,
                        measure_text_w(remaining_label, &fmt_10_b_c),
                    );
                    let title_right = badge.map_or(width_dips - 10.0, |(left, _)| left - 8.0);
                    draw_text(
                        active_task,
                        &fmt_11_l,
                        rect(30.0, 0.0, title_right, height_dips),
                        &p_brush,
                    );
                    if let Some((chip_l, chip_r)) = badge {
                        let chip_h = 20.0_f32;
                        let chip_bg = if is_dark {
                            color_rgba(0xff, 0xff, 0xff, 0.10)
                        } else {
                            color_rgba(0x00, 0x00, 0x00, 0.08)
                        };
                        let chip_b = dc.CreateSolidColorBrush(&chip_bg, None)?;
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(chip_l, cy - chip_h * 0.5, chip_r, cy + chip_h * 0.5),
                                radiusX: chip_h * 0.5,
                                radiusY: chip_h * 0.5,
                            },
                            &chip_b,
                        );
                        draw_text(
                            remaining_label,
                            &fmt_10_b_c,
                            rect(chip_l, cy - chip_h * 0.5, chip_r, cy + chip_h * 0.5),
                            &s_brush,
                        );
                    }
                }
                WidgetChipSpec::FileDrop {
                    count_label,
                    types_summary,
                } => {
                    draw_card(border_rgb)?;
                    // Left-aligned folder icon + bold `3 dosya` + quiet muted monochrome `PDF · PNG · MD`.
                    let icon_x = 16.0_f32;
                    draw_chip_icon(
                        self,
                        &self.d2d_factory,
                        dc,
                        &WidgetIcon::Glyph(0xE8B7),
                        icon_x,
                        cy,
                        13.5,
                        pal.text_secondary,
                    )?;
                    let count_w = (count_label.chars().count() as f32 * 6.8 + 8.0)
                        .clamp(40.0, (width_dips - 40.0).max(40.0));
                    let count_l = 30.0_f32;
                    let count_r = (count_l + count_w).min(width_dips - 8.0);
                    draw_text(
                        count_label,
                        &fmt_11_b_l,
                        rect(count_l, 0.0, count_r, height_dips),
                        &p_brush,
                    );
                    let meta_l = count_r + 6.0;
                    if !types_summary.is_empty() && width_dips - meta_l >= 24.0 {
                        draw_text(
                            types_summary,
                            &fmt_10_l,
                            rect(meta_l, 0.0, width_dips - 8.0, height_dips),
                            &s_brush,
                        );
                    }
                }
                WidgetChipSpec::Icon { icon, icon_color } => {
                    draw_card(border_rgb)?;
                    // `draw_chip_icon` maps `size_dips` to `size_dips * 1.2` DIPs dest box;
                    // ~13.3 DIPs produces the same ~16x16 optical icon size as other widgets.
                    draw_chip_icon(
                        self,
                        &self.d2d_factory,
                        dc,
                        icon,
                        width_dips * 0.5,
                        cy,
                        (height_dips * 0.34).clamp(12.5, 14.5),
                        *icon_color,
                    )?;
                }
                WidgetChipSpec::AiDual { .. }
                | WidgetChipSpec::AiOpenCode { .. }
                | WidgetChipSpec::AiCopilot { .. }
                | WidgetChipSpec::AiBalance { .. } => {
                    draw_card(border_rgb)?;
                    draw_ai_body(width_dips)?;
                }
                WidgetChipSpec::Analytics {
                    provider_id,
                    label,
                    value_text,
                    trend_positive,
                    ..
                } => {
                    let icon = match *provider_id {
                        "dev_plausible" => crate::widgets::IslandDevIcon::Plausible,
                        "dev_datafast" => crate::widgets::IslandDevIcon::DataFast,
                        _ => crate::widgets::IslandDevIcon::Dub,
                    };
                    let short_name = label.split(" · ").next().unwrap_or(label).trim();
                    draw_dev_pill(
                        icon,
                        short_name,
                        Some(value_text.as_str()),
                        trend_positive.unwrap_or(false),
                        false,
                        None,
                        None,
                    )?;
                }
                WidgetChipSpec::Social {
                    label,
                    brand_color,
                    playback,
                    ambient: Some(_),
                    ..
                } => {
                    self.paint_video_playback_pill(
                        dc,
                        label,
                        playback.as_ref(),
                        *brand_color,
                        width_dips,
                        height_dips,
                        dark_sky,
                    )?;
                }
                WidgetChipSpec::Social {
                    widget_id,
                    brand_color,
                    label,
                    value_text,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    draw_brand(widget_id, rect(10.0, cy - 8.0, 26.0, cy + 8.0), *brand_color)?;
                    if width_dips >= 96.0 && height_dips >= 30.0 && !label.is_empty() {
                        draw_vdiv(32.0, 18.0);
                        let tx = 39.0;
                        let mid = height_dips * 0.49;
                        draw_text(
                            label,
                            &fmt_10_l,
                            rect(tx, (mid - 13.0).max(2.0), width_dips - 8.0, mid),
                            &s_brush,
                        );
                        draw_text(
                            value_text,
                            &fmt_12_b_l,
                            rect(
                                tx,
                                mid - 0.5,
                                width_dips - 8.0,
                                (mid + 14.0).min(height_dips - 3.0),
                            ),
                            &p_brush,
                        );
                    } else {
                        draw_text(
                            value_text,
                            &fmt_13_b_l,
                            rect(31.0, 0.0, width_dips - 8.0, height_dips),
                            &p_brush,
                        );
                    }
                }
                WidgetChipSpec::SocialFollowers {
                    widget_id,
                    brand_color,
                    handle,
                    primary_count,
                    secondary_count,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    draw_brand(widget_id, rect(10.0, cy - 8.0, 26.0, cy + 8.0), *brand_color)?;
                    let value_display = match secondary_count {
                        Some(sec) => format!("{sec}  |  {primary_count}"),
                        None => primary_count.clone(),
                    };
                    if width_dips >= 96.0 && height_dips >= 30.0 && !handle.is_empty() {
                        draw_vdiv(32.0, 18.0);
                        let tx = 39.0;
                        let mid = height_dips * 0.49;
                        draw_text(
                            handle,
                            &fmt_10_l,
                            rect(tx, (mid - 13.0).max(2.0), width_dips - 8.0, mid),
                            &s_brush,
                        );
                        draw_text(
                            &value_display,
                            &fmt_12_b_l,
                            rect(
                                tx,
                                mid - 0.5,
                                width_dips - 8.0,
                                (mid + 14.0).min(height_dips - 3.0),
                            ),
                            &p_brush,
                        );
                    } else {
                        draw_text(
                            &value_display,
                            &fmt_13_b_l,
                            rect(31.0, 0.0, width_dips - 8.0, height_dips),
                            &p_brush,
                        );
                    }
                }
                WidgetChipSpec::Simple {
                    icon,
                    icon_color,
                    top,
                    bottom,
                } => draw_two_line_chip(TwoLine {
                    icon,
                    color: *icon_color,
                    primary: top.as_str(),
                    secondary: bottom.as_str(),
                    ratio: None,
                    primary_format: &fmt_11_b_l,
                    secondary_format: &fmt_11_l,
                })?,
                WidgetChipSpec::Custom {
                    label,
                    value,
                    ratio,
                    icon,
                    color,
                    ..
                } => draw_two_line_chip(TwoLine {
                    icon,
                    color: *color,
                    primary: value.as_str(),
                    secondary: label.as_str(),
                    ratio: *ratio,
                    primary_format: &fmt_11_b_l,
                    secondary_format: &fmt_11_l,
                })?,
                WidgetChipSpec::GitHubPrIssues {
                    prs,
                    issues,
                    available,
                } => {
                    draw_card(border_rgb)?;
                    let pad = 9.0_f32;
                    let logo_sz = 14.0_f32;
                    let _ = design::brand_paths::draw_brand_logo(
                        &self.d2d_factory,
                        dc,
                        "dev_github_notifications",
                        rect(pad, cy - logo_sz * 0.5, pad + logo_sz, cy + logo_sz * 0.5),
                        pal.text_primary,
                        if *available { 0.96 } else { 0.65 },
                    );
                    let pr_col = if *available {
                        if is_dark { (0x3f, 0xb9, 0x50) } else { (0x1a, 0x7f, 0x37) }
                    } else {
                        pal.text_secondary
                    };
                    let issue_col = if *available {
                        if is_dark { (0x58, 0xa6, 0xff) } else { (0x09, 0x69, 0xda) }
                    } else {
                        pal.text_secondary
                    };
                    let rx = pad + logo_sz + 7.0;
                    let right = (width_dips - pad).max(rx + 40.0);
                    let div_x = rx + (right - rx) * 0.5;
                    let icon_sz = 11.5_f32;
                    let text_brush = if *available { &p_brush } else { &s_brush };
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_PR_PATH,
                        rect(rx, cy - icon_sz * 0.5, rx + icon_sz, cy + icon_sz * 0.5),
                        pr_col,
                        0.98,
                    );
                    draw_text(
                        prs,
                        &fmt_12_b_l,
                        rect(rx + icon_sz + 3.5, 0.0, (div_x - 4.0).max(rx + icon_sz + 8.0), height_dips),
                        text_brush,
                    );
                    draw_vdiv(div_x, (height_dips - 16.0).max(12.0));
                    let ix = div_x + 5.5;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_ISSUE_PATH,
                        rect(ix, cy - icon_sz * 0.5, ix + icon_sz, cy + icon_sz * 0.5),
                        issue_col,
                        0.98,
                    );
                    draw_text(
                        issues,
                        &fmt_12_b_l,
                        rect(ix + icon_sz + 3.5, 0.0, right.max(ix + icon_sz + 8.0), height_dips),
                        text_brush,
                    );
                }
                WidgetChipSpec::GitHubStars {
                    stars,
                    delta,
                    sparkline,
                    available,
                } => {
                    draw_card(border_rgb)?;
                    let pad = 9.0_f32;
                    let star_col = if is_dark {
                        (0xfb, 0xbf, 0x24)
                    } else {
                        (0xd9, 0x77, 0x06)
                    };
                    let delta_col = if is_dark {
                        (0x3f, 0xb9, 0x50)
                    } else {
                        (0x1a, 0x7f, 0x37)
                    };
                    let star_sz = 13.5_f32;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_STAR_PATH,
                        rect(pad, cy - star_sz * 0.5, pad + star_sz, cy + star_sz * 0.5),
                        if *available { star_col } else { pal.text_secondary },
                        0.98,
                    );
                    let show_spark = width_dips >= 112.0;
                    let sw = if show_spark {
                        (width_dips * 0.34).clamp(36.0, 52.0)
                    } else {
                        0.0
                    };
                    let sx = width_dips - pad - sw;
                    let tx = pad + star_sz + 5.5;
                    let text_right = if show_spark {
                        (sx - 6.0).max(tx + 24.0)
                    } else {
                        (width_dips - pad).max(tx + 24.0)
                    };
                    let text_brush = if *available { &p_brush } else { &s_brush };
                    if let Some(delta_text) = delta {
                        let positive = delta_text.starts_with('+') && delta_text != "+0";
                        let delta_brush = if positive {
                            dc.CreateSolidColorBrush(
                                &color_rgba(delta_col.0, delta_col.1, delta_col.2, 0.98),
                                None,
                            )?
                        } else {
                            s_brush.clone()
                        };
                        draw_text(
                            stars,
                            &fmt_12_b_l,
                            rect(tx, (cy - 13.5).max(1.0), text_right, cy + 1.0),
                            text_brush,
                        );
                        draw_text(
                            delta_text,
                            &fmt_10_b_l,
                            rect(tx, cy - 0.5, text_right, (cy + 13.5).min(height_dips - 1.0)),
                            &delta_brush,
                        );
                    } else {
                        draw_text(
                            stars,
                            &fmt_12_b_l,
                            rect(tx, 0.0, text_right, height_dips),
                            text_brush,
                        );
                    }
                    if show_spark {
                        let sy = 6.0_f32;
                        let sh = (height_dips - 12.0).max(14.0);
                        let lane_rr = rrect(sx, sy, sx + sw, sy + sh, 4.0);
                        let lane_bg = dc.CreateSolidColorBrush(
                            &if is_dark {
                                color_rgba(0xff, 0xff, 0xff, 0.045)
                            } else {
                                color_rgba(0x00, 0x00, 0x00, 0.04)
                            },
                            None,
                        )?;
                        dc.FillRoundedRectangle(&lane_rr, &lane_bg);
                        if !sparkline.is_empty() {
                            let pts: Vec<Vector2> = if sparkline.len() >= 2 {
                                let n = sparkline.len();
                                sparkline
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &v)| Vector2 {
                                        X: sx + 2.0 + (i as f32 / (n - 1) as f32) * (sw - 4.0),
                                        Y: (sy + sh - 2.5) - v.clamp(0.0, 1.0) * (sh - 5.5),
                                    })
                                    .collect()
                            } else {
                                let y = (sy + sh - 2.5) - sparkline[0].clamp(0.0, 1.0) * (sh - 5.5);
                                vec![
                                    Vector2 { X: sx + 2.0, Y: y },
                                    Vector2 { X: sx + sw - 2.0, Y: y },
                                ]
                            };
                            let build_path = |closed: bool| -> Result<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
                                let path = self.d2d_factory.CreatePathGeometry()?;
                                let sink = path.Open()?;
                                sink.BeginFigure(
                                    pts[0],
                                    if closed {
                                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED
                                    } else {
                                        D2D1_FIGURE_BEGIN_HOLLOW
                                    },
                                );
                                for pair in pts.windows(2) {
                                    let (p0, p1) = (pair[0], pair[1]);
                                    let mx = (p0.X + p1.X) * 0.5;
                                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                                        point1: Vector2 { X: mx, Y: p0.Y },
                                        point2: Vector2 { X: mx, Y: p1.Y },
                                        point3: p1,
                                    });
                                }
                                if closed {
                                    let tip = *pts.last().unwrap_or(&pts[0]);
                                    sink.AddLine(Vector2 { X: tip.X, Y: sy + sh - 2.0 });
                                    sink.AddLine(Vector2 { X: pts[0].X, Y: sy + sh - 2.0 });
                                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                                } else {
                                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                }
                                sink.Close()?;
                                Ok(path.into())
                            };
                            let area = build_path(true)?;
                            let area_b = linear_grad_brush(
                                dc,
                                (sx, sy),
                                (sx, sy + sh),
                                &[
                                    (0.0, color_rgba(star_col.0, star_col.1, star_col.2, 0.34)),
                                    (1.0, color_rgba(star_col.0, star_col.1, star_col.2, 0.03)),
                                ],
                            )?;
                            dc.FillGeometry(&area, &area_b, None);
                            let line = build_path(false)?;
                            let line_b = dc.CreateSolidColorBrush(
                                &color_rgba(star_col.0, star_col.1, star_col.2, 0.98),
                                None,
                            )?;
                            dc.DrawGeometry(&line, &line_b, 1.45, Some(&stroke));
                            if let Some(&tip) = pts.last() {
                                dc.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: tip,
                                        radiusX: 1.6,
                                        radiusY: 1.6,
                                    },
                                    &line_b,
                                );
                            }
                        }
                    }
                }
                WidgetChipSpec::Heatmap { palette, cells, .. } => {
                    draw_card(border_rgb)?;
                    const ROWS: usize = 3;
                    const COLS: usize = 10;
                    let gap = 2.2_f32;
                    let avail_w = (width_dips - 14.0).max(20.0);
                    let avail_h = (height_dips - 12.0).max(12.0);
                    let cell = ((avail_w - gap * (COLS as f32 - 1.0)) / COLS as f32)
                        .min((avail_h - gap * (ROWS as f32 - 1.0)) / ROWS as f32)
                        .clamp(4.0, 9.0);
                    let grid_w = cell * COLS as f32 + gap * (COLS as f32 - 1.0);
                    let grid_h = cell * ROWS as f32 + gap * (ROWS as f32 - 1.0);
                    let ox = (width_dips - grid_w) * 0.5;
                    let oy = (height_dips - grid_h) * 0.5;
                    let cr = (cell * 0.24).clamp(1.2, 2.2);
                    let mut brushes = Vec::with_capacity(5);
                    for level in 0..=4u8 {
                        let (rgb, alpha) = palette.level_rgba(level, is_dark);
                        brushes.push(dc.CreateSolidColorBrush(
                            &color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                            None,
                        )?);
                    }
                    for col in 0..COLS {
                        for row in 0..ROWS {
                            let idx = col * ROWS + row;
                            let level = usize::from(cells[idx].min(4));
                            let x = ox + col as f32 * (cell + gap);
                            let y = oy + row as f32 * (cell + gap);
                            dc.FillRoundedRectangle(
                                &rrect(x, y, x + cell, y + cell, cr),
                                &brushes[level],
                            );
                        }
                    }
                }
                WidgetChipSpec::IslandDevPill {
                    icon,
                    primary,
                    secondary,
                    secondary_positive,
                    primary_mono,
                    progress,
                    heatmap_strip,
                } => {
                    draw_dev_pill(
                        *icon,
                        primary,
                        secondary.as_deref(),
                        *secondary_positive,
                        *primary_mono,
                        *progress,
                        heatmap_strip.as_ref(),
                    )?;
                }
                WidgetChipSpec::Calendar {
                    available,
                    mood,
                    primary,
                    secondary,
                    has_meeting_link,
                } => {
                    if !*available && atmosphere.is_none() {
                        draw_card(border_rgb)?;
                    }
                    let ink = surface_ink.unwrap_or(if *available {
                        SurfaceAtmosphere::ink(dark_sky)
                    } else {
                        pal.text_primary
                    });
                    let ink_brush = dc.CreateSolidColorBrush(
                        &color_rgba(ink.0, ink.1, ink.2, 1.0),
                        None,
                    )?;
                    let sub_ink_brush = if surface_ink.is_some() {
                        dc.CreateSolidColorBrush(&color_rgba(ink.0, ink.1, ink.2, 0.88), None)?
                    } else {
                        dc.CreateSolidColorBrush(
                            &color_rgba(
                                pal.text_secondary.0,
                                pal.text_secondary.1,
                                pal.text_secondary.2,
                                0.90,
                            ),
                            None,
                        )?
                    };
                    let glyph_col = if forced_colors {
                        ink
                    } else if let Some((_, sky)) = atmosphere {
                        sky.accent
                    } else {
                        pal.text_secondary
                    };
                    // Video-call glyph when actively in a joinable call, calendar leaf otherwise.
                    let leading_glyph = if *has_meeting_link
                        && *mood == crate::widgets::telemetry::CalendarMood::InMeeting
                    {
                        "\u{E714}"
                    } else {
                        "\u{E787}"
                    };
                    draw_glyph(
                        leading_glyph,
                        rect(7.0, 0.0, 24.0, height_dips),
                        13.0,
                        glyph_col,
                        0.96,
                    )?;
                    let text_l = 27.0;
                    let has_motif = *available
                        && atmosphere.is_some()
                        && width_dips >= 120.0
                        && chrome != ChipChrome::Bare;
                    let text_r = if has_motif {
                        (width_dips - 28.0).max(text_l + 24.0)
                    } else {
                        (width_dips - 8.0).max(text_l + 16.0)
                    };
                    let two_lines_fit =
                        height_dips >= 28.0 && width_dips >= 116.0 && !secondary.is_empty();
                    if two_lines_fit {
                        let mid = height_dips * 0.5;
                        draw_text(
                            primary,
                            &fmt_11_b_l,
                            rect(text_l, (mid - 12.0).max(1.0), text_r, mid + 1.5),
                            &ink_brush,
                        );
                        draw_text(
                            secondary,
                            &fmt_10_l,
                            rect(
                                text_l,
                                mid + 0.5,
                                text_r,
                                (mid + 12.5).min(height_dips - 2.0),
                            ),
                            &sub_ink_brush,
                        );
                    } else {
                        draw_text(
                            primary,
                            &fmt_11_b_l,
                            rect(text_l, 0.0, text_r, height_dips),
                            &ink_brush,
                        );
                    }
                    if has_motif && let Some((scene, sky)) = atmosphere {
                        dc.PushAxisAlignedClip(
                            &rect(0.0, 0.0, width_dips, height_dips),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        let motif_res = draw_atmosphere_motif(
                            &self.d2d_factory,
                            dc,
                            width_dips - 16.0,
                            cy,
                            scene,
                            sky,
                            dark_sky,
                            0.22,
                        );
                        dc.PopAxisAlignedClip();
                        motif_res?;
                    }
                }
            }
            Ok(())
        })
    }
}

fn draw_live_backdrop(
    dc: &ID2D1DeviceContext,
    (width, height): (f32, f32),
    radius: f32,
    dark: bool,
    interaction: WidgetInteraction,
    (border, thickness): (Option<Rgb>, f32),
) -> Result<()> {
    let bounds = rrect(0.0, 0.0, width, height, radius);
    let ((r, g, b), alpha) = crate::platform::win32::forced_window_colors()
        .map_or_else(|| crate::widgets::live_scrim(dark), |(_, bg)| (bg, 1.0));
    // SAFETY: the brushes and target belong to this surface's active draw call.
    unsafe {
        draw_chip_overlay(dc, width, height, dark, interaction)?;
        let veil = dc.CreateSolidColorBrush(&color_rgba(r, g, b, alpha), None)?;
        dc.FillRoundedRectangle(&bounds, &veil);
        if let Some((r, g, b)) = border
            && thickness > 0.0
        {
            let rim = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 0.85), None)?;
            dc.DrawRoundedRectangle(&bounds, &rim, thickness, None);
        }
    }
    Ok(())
}

fn draw_atmospheric_chip_backdrop(
    dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
    (width_dips, height_dips): (f32, f32),
    radius: f32,
    sky: crate::widgets::media_ambient::AmbientPalette,
    dark_sky: bool,
    interaction: WidgetInteraction,
    border_rgb: Option<Rgb>,
) -> Result<()> {
    // SAFETY: all device-dependent brushes are local to this chip's device context.
    unsafe {
        // Period gradient wash: the exact three sRGB stops as a diagonal
        // 0% -> 52% -> 100% mesh at restrained dock opacity (+hover/press).
        let boost = match interaction {
            WidgetInteraction::Idle => 0.0,
            WidgetInteraction::Hovered(_) => 0.06,
            WidgetInteraction::Pressed(_) => 0.10,
        };
        let wash_a = if dark_sky { 0.38 + boost } else { 0.24 + boost };
        let [a, b, c] = sky.colors.map(|(r, g, b)| color_rgba(r, g, b, wash_a));
        let wash = linear_grad_brush(
            dc,
            (0.0, 0.0),
            (width_dips, height_dips),
            &[(0.0, a), (0.52, b), (1.0, c)],
        )?;
        dc.FillRoundedRectangle(&rrect(0.0, 0.0, width_dips, height_dips, radius), &wash);
        // Accent hairline rim (an explicit custom border color wins).
        let rim_col = border_rgb.unwrap_or(sky.accent);
        let rim_a = match interaction {
            WidgetInteraction::Idle => 0.30,
            WidgetInteraction::Hovered(_) => 0.48,
            WidgetInteraction::Pressed(_) => 0.62,
        };
        let rim =
            dc.CreateSolidColorBrush(&color_rgba(rim_col.0, rim_col.1, rim_col.2, rim_a), None)?;
        dc.DrawRoundedRectangle(
            &rrect(0.5, 0.5, width_dips - 0.5, height_dips - 0.5, radius),
            &rim,
            1.0,
            None,
        );
    }
    Ok(())
}

/// A static 22 DIP halo and weather, celestial, or reactive built-in silhouette,
/// shared by chips and flyout heroes.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_atmosphere_motif(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scene: SurfaceAtmosphere,
    pal: crate::widgets::media_ambient::AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
) -> Result<()> {
    // SAFETY: forwards to draw_atmosphere_motif_with_progress with the caller's live target.
    unsafe {
        draw_atmosphere_motif_with_progress(
            factory, dc, cx, cy, scene, pal, is_dark, halo_alpha, 0.0,
        )
    }
}

/// Variant of [`draw_atmosphere_motif`] accepting normalized progress (`0.0..=1.0`)
/// for Countdown and DayProgress motifs.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_atmosphere_motif_with_progress(
    factory: &ID2D1Factory1,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scene: SurfaceAtmosphere,
    pal: crate::widgets::media_ambient::AmbientPalette,
    is_dark: bool,
    halo_alpha: f32,
    progress: f32,
) -> Result<()> {
    use crate::widgets::{WeatherKind, telemetry::PrayerPeriod};
    use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
    // SAFETY: all brushes and geometry are used on the caller's live render target.
    unsafe {
        let body_a = if is_dark { 0.55 } else { 0.45 };
        // Soft accent halo (22 DIP wide on chip / 44 DIP on flyout when scaled 2x).
        let halo = dc.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, halo_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                },
            ],
            windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let halo_brush = dc.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: 11.0,
                radiusY: 11.0,
            },
            None,
            &halo,
        )?;
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: 11.0,
                radiusY: 11.0,
            },
            &halo_brush,
        );
        // Use a crisp solar disc inside the soft halo, even at chip size.
        let draw_mini_sun = |cx: f32, cy: f32, r: f32, brush: &ID2D1SolidColorBrush| {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
        };
        let draw_sun_with_rays = |brush: &ID2D1SolidColorBrush| {
            draw_mini_sun(cx, cy, 3.4, brush);
            for (dx, dy) in [
                (1.0, 0.0),
                (0.0, 1.0),
                (-1.0, 0.0),
                (0.0, -1.0),
                (0.707, 0.707),
                (-0.707, 0.707),
                (-0.707, -0.707),
                (0.707, -0.707),
            ] {
                dc.DrawLine(
                    Vector2 {
                        X: cx + dx * 5.0,
                        Y: cy + dy * 5.0,
                    },
                    Vector2 {
                        X: cx + dx * 7.5,
                        Y: cy + dy * 7.5,
                    },
                    brush,
                    0.9,
                    None,
                );
            }
        };
        // Flat miniature glow behind the market equilibrium line.
        let draw_mini_band = |cx: f32, cy: f32, rx: f32, ry: f32| -> Result<()> {
            let col = dc.CreateGradientStopCollection(
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.7),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, 0.0),
                    },
                ],
                windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = dc.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: Vector2 { X: cx, Y: cy },
                    gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                    radiusX: rx,
                    radiusY: ry,
                },
                None,
                &col,
            )?;
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: rx,
                    radiusY: ry,
                },
                &brush,
            );
            Ok(())
        };
        // Twitch broadcast-reactive motif: an on-air dot with radiating signal-wave
        // arcs while live, or a dim standby antenna dot while every channel is offline.
        if let SurfaceAtmosphere::LiveStream { live_count } = scene {
            if live_count > 0 {
                let glow = dc.CreateGradientStopCollection(
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(0xf4, 0x3f, 0x5e, body_a * 0.62),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(0xf4, 0x3f, 0x5e, 0.0),
                        },
                    ],
                    windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let glow_brush = dc.CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: Vector2 { X: cx - 2.0, Y: cy },
                        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                        radiusX: 6.5,
                        radiusY: 6.5,
                    },
                    None,
                    &glow,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 6.5,
                        radiusY: 6.5,
                    },
                    &glow_brush,
                );
                let dot =
                    dc.CreateSolidColorBrush(&color_rgba(0xf4, 0x3f, 0x5e, body_a.max(0.9)), None)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &dot,
                );
                // Right-facing concentric arcs read as a broadcast signal.
                // Create the brush before pushing the clip so an error never leaves the
                // D2D clip stack unbalanced.
                let arc = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.9),
                    None,
                )?;
                dc.PushAxisAlignedClip(
                    &rect(cx - 2.0, cy - 9.0, cx + 10.0, cy + 9.0),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                for r in [4.0_f32, 6.5, 9.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: cx - 2.0, Y: cy },
                            radiusX: r,
                            radiusY: r,
                        },
                        &arc,
                        1.0,
                        None,
                    );
                }
                dc.PopAxisAlignedClip();
            } else {
                let muted = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.62),
                    None,
                )?;
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy + 1.5 },
                    Vector2 { X: cx, Y: cy - 5.0 },
                    &muted,
                    1.0,
                    None,
                );
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy + 2.0 },
                        radiusX: 1.5,
                        radiusY: 1.5,
                    },
                    &muted,
                );
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy - 6.0 },
                        radiusX: 1.6,
                        radiusY: 1.6,
                    },
                    &muted,
                    0.9,
                    None,
                );
            }
            return Ok(());
        }
        // Analytics headers carry their own bespoke geometric brand motif.
        if let SurfaceAtmosphere::Analytics(kind) = scene {
            return draw_analytics_motif(dc, cx, cy, kind, pal, body_a);
        }
        // Kick broadcast-reactive motif: glowing neon-green live beacon + concentric
        // broadcast signal arcs while live, or a quiet standby dot when offline.
        if let SurfaceAtmosphere::KickLive { live_count } = scene {
            if live_count > 0 {
                let beacon = if is_dark {
                    (0x53u8, 0xfc, 0x18)
                } else {
                    pal.accent
                };
                let glow = dc.CreateGradientStopCollection(
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(beacon.0, beacon.1, beacon.2, body_a * 0.65),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(beacon.0, beacon.1, beacon.2, 0.0),
                        },
                    ],
                    windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let glow_brush = dc.CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: Vector2 { X: cx - 2.0, Y: cy },
                        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                        radiusX: 6.5,
                        radiusY: 6.5,
                    },
                    None,
                    &glow,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 6.5,
                        radiusY: 6.5,
                    },
                    &glow_brush,
                );
                let dot = dc.CreateSolidColorBrush(
                    &color_rgba(beacon.0, beacon.1, beacon.2, body_a.max(0.92)),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx - 2.0, Y: cy },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    },
                    &dot,
                );
                // Right-facing concentric broadcast signal arcs.
                // Create the brush before pushing the clip so an error never leaves the
                // D2D clip stack unbalanced.
                let arc = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.9),
                    None,
                )?;
                dc.PushAxisAlignedClip(
                    &rect(cx - 2.0, cy - 9.0, cx + 10.0, cy + 9.0),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                for r in [4.0_f32, 6.5, 9.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: cx - 2.0, Y: cy },
                            radiusX: r,
                            radiusY: r,
                        },
                        &arc,
                        1.0,
                        None,
                    );
                }
                dc.PopAxisAlignedClip();
            } else {
                let ring = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.42),
                    None,
                )?;
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 4.2,
                        radiusY: 4.2,
                    },
                    &ring,
                    0.9,
                    None,
                );
                let dot = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.65),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 1.9,
                        radiusY: 1.9,
                    },
                    &dot,
                );
            }
            return Ok(());
        }
        // Clock and clear weather reuse the six established celestial silhouettes.
        let period = match scene {
            SurfaceAtmosphere::Caffeine(mood) => {
                return super::caffeine::draw_caffeine_motif(
                    factory, dc, cx, cy, mood, pal, is_dark, halo_alpha,
                );
            }
            SurfaceAtmosphere::Calendar(mood) => {
                use crate::widgets::telemetry::CalendarMood;
                use windows::Win32::Graphics::Direct2D::Common::{
                    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
                };
                use windows::Win32::Graphics::Direct2D::{
                    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
                    D2D1_SWEEP_DIRECTION_CLOCKWISE,
                };
                let stroke_a = if is_dark { 0.72 } else { 0.62 };
                let soft_a = if is_dark { 0.24 } else { 0.18 };
                let accent_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, stroke_a),
                    None,
                )?;
                let track_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, soft_a),
                    None,
                )?;
                let fill_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.48),
                    None,
                )?;

                // Orbital countdown ring around the desk calendar leaf.
                let ring_r = 9.0_f32;
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: ring_r,
                        radiusY: ring_r,
                    },
                    &track_brush,
                    1.0,
                    None,
                );
                match mood {
                    CalendarMood::InMeeting => {
                        dc.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: cx, Y: cy },
                                radiusX: ring_r,
                                radiusY: ring_r,
                            },
                            &accent_brush,
                            1.35,
                            None,
                        );
                        // Glowing live beacon at top-right of the orbit.
                        let beacon_a = if is_dark { 0.95 } else { 0.85 };
                        let beacon = dc.CreateSolidColorBrush(
                            &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, beacon_a),
                            None,
                        )?;
                        dc.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    X: cx + ring_r * 0.707,
                                    Y: cy - ring_r * 0.707,
                                },
                                radiusX: 1.8,
                                radiusY: 1.8,
                            },
                            &beacon,
                        );
                    }
                    CalendarMood::UpcomingSoon
                    | CalendarMood::UpcomingLater
                    | CalendarMood::Free => {
                        let sweep_deg: f32 = match mood {
                            CalendarMood::UpcomingSoon => 270.0,
                            CalendarMood::UpcomingLater => 150.0,
                            CalendarMood::Free => 95.0,
                            CalendarMood::InMeeting => 360.0,
                        };
                        let start_rad = -std::f32::consts::FRAC_PI_2;
                        let end_rad = start_rad + sweep_deg.to_radians();
                        let start_pt = Vector2 {
                            X: cx + ring_r * start_rad.cos(),
                            Y: cy + ring_r * start_rad.sin(),
                        };
                        let end_pt = Vector2 {
                            X: cx + ring_r * end_rad.cos(),
                            Y: cy + ring_r * end_rad.sin(),
                        };
                        let geo = factory.CreatePathGeometry()?;
                        let sink = geo.Open()?;
                        sink.BeginFigure(start_pt, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: end_pt,
                            size: D2D_SIZE_F {
                                width: ring_r,
                                height: ring_r,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: if sweep_deg > 180.0 {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        sink.Close()?;
                        let stroke_w = if mood == CalendarMood::UpcomingSoon {
                            1.35
                        } else {
                            1.1
                        };
                        dc.DrawGeometry(&geo, &accent_brush, stroke_w, None);
                        if mood == CalendarMood::UpcomingSoon {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: end_pt,
                                    radiusX: 1.4,
                                    radiusY: 1.4,
                                },
                                &accent_brush,
                            );
                        }
                    }
                }

                // Minimalist geometric desk calendar leaf inside the orbit:
                // rounded frame, twin top binding rings, header strip, and grid dots / check.
                let leaf = rrect(cx - 4.5, cy - 3.3, cx + 4.5, cy + 4.7, 1.5);
                dc.FillRoundedRectangle(
                    &rrect(cx - 4.5, cy - 3.3, cx + 4.5, cy - 1.1, 1.2),
                    &fill_brush,
                );
                dc.DrawRoundedRectangle(&leaf, &accent_brush, 0.95, None);
                dc.DrawLine(
                    Vector2 {
                        X: cx - 4.3,
                        Y: cy - 1.1,
                    },
                    Vector2 {
                        X: cx + 4.3,
                        Y: cy - 1.1,
                    },
                    &accent_brush,
                    0.75,
                    None,
                );
                // Twin top binding rings.
                for rx in [-2.1_f32, 2.1_f32] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + rx,
                            Y: cy - 4.8,
                        },
                        Vector2 {
                            X: cx + rx,
                            Y: cy - 2.3,
                        },
                        &accent_brush,
                        1.0,
                        None,
                    );
                }
                if mood == CalendarMood::Free {
                    // Calm minimalist checkmark inside the calendar leaf when schedule is clear.
                    dc.DrawLine(
                        Vector2 {
                            X: cx - 2.1,
                            Y: cy + 1.8,
                        },
                        Vector2 {
                            X: cx - 0.5,
                            Y: cy + 3.2,
                        },
                        &accent_brush,
                        1.05,
                        None,
                    );
                    dc.DrawLine(
                        Vector2 {
                            X: cx - 0.5,
                            Y: cy + 3.2,
                        },
                        Vector2 {
                            X: cx + 2.3,
                            Y: cy + 0.4,
                        },
                        &accent_brush,
                        1.05,
                        None,
                    );
                } else {
                    // Subtle 3x2 grid dots inside the desk calendar body.
                    for dy in [0.7_f32, 2.7_f32] {
                        for dx in [-2.2_f32, 0.0_f32, 2.2_f32] {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: cx + dx,
                                        Y: cy + dy,
                                    },
                                    radiusX: 0.6,
                                    radiusY: 0.6,
                                },
                                &accent_brush,
                            );
                        }
                    }
                }
                return Ok(());
            }
            SurfaceAtmosphere::Prayer(period) => period,
            SurfaceAtmosphere::Developer(kind) => {
                return draw_developer_motif(dc, cx, cy, kind, pal, is_dark, body_a);
            }
            // Handled by the dedicated broadcast-reactive block above.
            SurfaceAtmosphere::KickLive { .. } => PrayerPeriod::Dhuhr,
            // Handled by the dedicated broadcast-reactive block above.
            SurfaceAtmosphere::LiveStream { .. } => PrayerPeriod::Dhuhr,
            SurfaceAtmosphere::Clock(time) => match time.minutes() {
                300..390 => PrayerPeriod::Fajr,
                390..495 => PrayerPeriod::Sunrise,
                495..960 => PrayerPeriod::Dhuhr,
                960..1065 => PrayerPeriod::Asr,
                1065..1200 => PrayerPeriod::Maghrib,
                1200..1290 => PrayerPeriod::Fajr,
                _ => PrayerPeriod::Isha,
            },
            SurfaceAtmosphere::Weather(WeatherKind::Clear, time)
                if crate::dock::dynamic_island::clear_weather_is_night(time.minutes()) =>
            {
                PrayerPeriod::Isha
            }
            SurfaceAtmosphere::WorldClock {
                active_is_night, ..
            } => {
                // Bespoke cartographic globe wireframe + curved meridian arcs + glowing city pin dot.
                let wire_col = pal.accent;
                let wire_outer = dc.CreateSolidColorBrush(
                    &color_rgba(wire_col.0, wire_col.1, wire_col.2, body_a * 0.92),
                    None,
                )?;
                let wire_inner = dc.CreateSolidColorBrush(
                    &color_rgba(wire_col.0, wire_col.1, wire_col.2, body_a * 0.62),
                    None,
                )?;
                let r = 6.8_f32;
                // Outer globe circle.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &wire_outer,
                    0.95,
                    None,
                );
                // Curved longitude meridian ellipse + central meridian axis.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: 3.1,
                        radiusY: r,
                    },
                    &wire_inner,
                    0.75,
                    None,
                );
                dc.DrawLine(
                    Vector2 { X: cx, Y: cy - r },
                    Vector2 { X: cx, Y: cy + r },
                    &wire_inner,
                    0.60,
                    None,
                );
                // Curved equator latitude ellipse + upper/lower parallels.
                dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: 2.35,
                    },
                    &wire_inner,
                    0.75,
                    None,
                );
                let lat_y = 3.7_f32;
                let lat_hw = (r * r - lat_y * lat_y).sqrt();
                for dy in [-lat_y, lat_y] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx - lat_hw,
                            Y: cy + dy,
                        },
                        Vector2 {
                            X: cx + lat_hw,
                            Y: cy + dy,
                        },
                        &wire_inner,
                        0.60,
                        None,
                    );
                }
                // Glowing city pin dot (golden for daytime city, silver-indigo for nighttime).
                let (pin_x, pin_y) = (cx + 2.9, cy - 2.3);
                let (glow_rgb, core_rgb) = if active_is_night {
                    ((0xc7, 0xd2, 0xfe), (0xf8, 0xfa, 0xff))
                } else {
                    ((0xfb, 0xbf, 0x24), (0xff, 0xf7, 0xd6))
                };
                let pin_stops = dc.CreateGradientStopCollection(
                    &[
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_rgba(glow_rgb.0, glow_rgb.1, glow_rgb.2, body_a * 1.15),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_rgba(glow_rgb.0, glow_rgb.1, glow_rgb.2, 0.0),
                        },
                    ],
                    windows::Win32::Graphics::Direct2D::D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let pin_glow = dc.CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: Vector2 { X: pin_x, Y: pin_y },
                        gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                        radiusX: 3.4,
                        radiusY: 3.4,
                    },
                    None,
                    &pin_stops,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: pin_x, Y: pin_y },
                        radiusX: 3.4,
                        radiusY: 3.4,
                    },
                    &pin_glow,
                );
                let pin_core = dc.CreateSolidColorBrush(
                    &color_rgba(
                        core_rgb.0,
                        core_rgb.1,
                        core_rgb.2,
                        (body_a + 0.35).min(0.96),
                    ),
                    None,
                )?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: pin_x, Y: pin_y },
                        radiusX: 1.35,
                        radiusY: 1.35,
                    },
                    &pin_core,
                );
                return Ok(());
            }
            SurfaceAtmosphere::Market(trend) => {
                use crate::widgets::telemetry::MarketTrend;
                let body_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a),
                    None,
                )?;
                let line_brush = dc.CreateSolidColorBrush(
                    &color_rgba(
                        pal.accent.0,
                        pal.accent.1,
                        pal.accent.2,
                        (body_a * 1.28).min(0.92),
                    ),
                    None,
                )?;
                let rail_brush = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a * 0.45),
                    None,
                )?;
                let draw_seg = |x1: f32,
                                y1: f32,
                                x2: f32,
                                y2: f32,
                                w: f32,
                                brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + x1,
                            Y: cy + y1,
                        },
                        Vector2 {
                            X: cx + x2,
                            Y: cy + y2,
                        },
                        brush,
                        w,
                        None,
                    );
                };
                match trend {
                    MarketTrend::Bullish => {
                        // Rising 3-candlestick formation + upward trajectory arrow.
                        for (x, wick_top, body_top, body_bot, wick_bot) in [
                            (-5.2_f32, 0.2_f32, 1.4_f32, 4.4_f32, 5.8_f32),
                            (0.0, -3.2, -1.7, 1.7, 3.3),
                            (5.2, -6.4, -4.8, -1.2, 0.2),
                        ] {
                            draw_seg(x, wick_top, x, wick_bot, 0.9, &body_brush);
                            dc.FillRoundedRectangle(
                                &rrect(
                                    cx + x - 1.35,
                                    cy + body_top,
                                    cx + x + 1.35,
                                    cy + body_bot,
                                    0.6,
                                ),
                                &body_brush,
                            );
                        }
                        for (x1, y1, x2, y2) in [
                            (-7.4, 5.2, -2.0, 2.0),
                            (-2.0, 2.0, 2.4, -1.2),
                            (2.4, -1.2, 7.4, -6.2),
                            (7.4, -6.2, 4.7, -6.2),
                            (7.4, -6.2, 7.4, -3.5),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                    }
                    MarketTrend::Bearish => {
                        // Falling 3-candlestick selloff formation + downward trajectory arrow.
                        for (x, wick_top, body_top, body_bot, wick_bot) in [
                            (-5.2_f32, -5.8_f32, -4.4_f32, -1.4_f32, -0.2_f32),
                            (0.0, -3.3, -1.7, 1.7, 3.2),
                            (5.2, -0.2, 1.2, 4.8, 6.4),
                        ] {
                            draw_seg(x, wick_top, x, wick_bot, 0.9, &body_brush);
                            dc.FillRoundedRectangle(
                                &rrect(
                                    cx + x - 1.35,
                                    cy + body_top,
                                    cx + x + 1.35,
                                    cy + body_bot,
                                    0.6,
                                ),
                                &body_brush,
                            );
                        }
                        for (x1, y1, x2, y2) in [
                            (-7.4, -5.2, -2.0, -2.0),
                            (-2.0, -2.0, 2.4, 1.2),
                            (2.4, 1.2, 7.4, 6.2),
                            (7.4, 6.2, 4.7, 6.2),
                            (7.4, 6.2, 7.4, 3.5),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                    }
                    MarketTrend::Flat => {
                        // Balanced equilibrium band + upper/lower channel rails + calm wave.
                        draw_mini_band(cx, cy, 8.6, 2.6)?;
                        draw_seg(-7.2, -3.5, 7.2, -3.5, 0.75, &rail_brush);
                        draw_seg(-7.2, 3.5, 7.2, 3.5, 0.75, &rail_brush);
                        for (x1, y1, x2, y2) in [
                            (-7.2, 0.0, -3.6, -1.1),
                            (-3.6, -1.1, 0.0, 0.2),
                            (0.0, 0.2, 3.6, 1.1),
                            (3.6, 1.1, 7.2, 0.0),
                        ] {
                            draw_seg(x1, y1, x2, y2, 1.05, &line_brush);
                        }
                        for (nx, ny) in [(-3.6_f32, -1.1_f32), (0.0, 0.2), (3.6, 1.1)] {
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: cx + nx,
                                        Y: cy + ny,
                                    },
                                    radiusX: 1.05,
                                    radiusY: 1.05,
                                },
                                &line_brush,
                            );
                        }
                    }
                }
                return Ok(());
            }
            SurfaceAtmosphere::Weather(kind, _) => {
                let ink = dc.CreateSolidColorBrush(
                    &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, body_a),
                    None,
                )?;
                let line = |x, y, x2, y2, brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    dc.DrawLine(Vector2 { X: cx + x, Y: cy + y }, Vector2 { X: cx + x2, Y: cy + y2 }, brush, 0.9, None);
                };
                if kind == WeatherKind::Clear {
                    // Match the crisp cloud silhouette with a solid solar disc and short rays.
                    draw_sun_with_rays(&ink);
                } else if kind == WeatherKind::Snow {
                    for (x, y, r) in [(-3.0, -2.0, 3.2), (3.5, 3.0, 2.3)] {
                        for (dx, dy) in [(0.0, r), (0.866 * r, 0.5 * r), (0.866 * r, -0.5 * r)] {
                            line(x - dx, y - dy, x + dx, y + dy, &ink);
                        }
                    }
                } else {
                    // Keep the halo soft, but give the small cloud a distinct silhouette.
                    let cloud = factory.CreatePathGeometry()?;
                    let sink = cloud.Open()?;
                    let point = |x: f32, y: f32| Vector2 {
                        X: cx + x,
                        Y: cy + y,
                    };
                    sink.BeginFigure(point(-4.5, 2.0), D2D1_FIGURE_BEGIN_FILLED);
                    for (x1, y1, x2, y2, x3, y3) in [
                        (-9.0, 2.0, -8.5, -4.0, -4.5, -3.5),
                        (-3.5, -7.5, 2.0, -8.0, 3.5, -3.5),
                        (8.5, -4.5, 9.5, 2.0, 5.0, 2.0),
                    ] {
                        sink.AddBezier(
                            &windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                                point1: point(x1, y1),
                                point2: point(x2, y2),
                                point3: point(x3, y3),
                            },
                        );
                    }
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink.Close()?;
                    dc.FillGeometry(&cloud, &ink, None);
                    if matches!(kind, WeatherKind::Rain | WeatherKind::Storm) {
                        for x in [-4.0, 0.0, 4.0] {
                            line(x, 2.2, x - 1.5, 5.5, &ink);
                        }
                    }
                    if kind == WeatherKind::Storm {
                        let flash =
                            dc.CreateSolidColorBrush(&color_rgba(255, 202, 104, 0.85), None)?;
                        for (x, y, x2, y2) in [
                            (2.0, -3.0, -0.5, 0.8),
                            (-0.5, 0.8, 1.8, 0.8),
                            (1.8, 0.8, -1.0, 4.6),
                        ] {
                            line(x, y, x2, y2, &flash);
                        }
                    }
                }
                return Ok(());
            }
            builtin if builtin.has_builtin_header() => {
                return super::builtin_motif::draw_builtin_motif(
                    factory,
                    dc,
                    (cx, cy),
                    builtin,
                    pal,
                    progress,
                );
            }
            // Analytics headers returned their bespoke motif above; keep the match total.
            SurfaceAtmosphere::Analytics(_) => return Ok(()),
            _ => return Ok(()),
        };
        let celestial_alpha = if is_dark { 0.9 } else { 0.8 };
        let horizon = dc.CreateSolidColorBrush(
            &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, celestial_alpha),
            None,
        )?;
        let draw_horizon = |y: f32, half_width: f32| {
            dc.DrawLine(
                Vector2 {
                    X: cx - half_width,
                    Y: y,
                },
                Vector2 {
                    X: cx + half_width,
                    Y: y,
                },
                &horizon,
                0.9,
                None,
            );
        };
        let solar_rgb = if is_dark {
            (0xfb, 0xbf, 0x24)
        } else {
            (0xb4, 0x53, 0x09)
        };
        let solar = dc.CreateSolidColorBrush(
            &color_rgba(solar_rgb.0, solar_rgb.1, solar_rgb.2, celestial_alpha),
            None,
        )?;
        match period {
            PrayerPeriod::Fajr => {
                draw_chip_crescent(factory, dc, cx, cy, 3.6, pal.accent, celestial_alpha)?;
                draw_horizon(cy + 6.5, 7.0);
            }
            PrayerPeriod::Sunrise => {
                dc.PushAxisAlignedClip(
                    &rect(cx - 24.0, cy - 24.0, cx + 24.0, cy),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                draw_mini_sun(cx, cy, 4.0, &solar);
                dc.PopAxisAlignedClip();
                draw_horizon(cy + 1.0, 8.0);
            }
            PrayerPeriod::Dhuhr => {
                draw_sun_with_rays(&solar);
            }
            PrayerPeriod::Asr => {
                draw_mini_sun(cx, cy - 1.5, 3.8, &solar);
                draw_horizon(cy + 4.0, 5.0);
            }
            PrayerPeriod::Maghrib => {
                let horizon = cy - 0.8;
                dc.PushAxisAlignedClip(
                    &rect(cx - 24.0, cy - 24.0, cx + 24.0, horizon),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                draw_mini_sun(cx, cy + 2.0, 4.2, &solar);
                dc.PopAxisAlignedClip();
                draw_horizon(horizon, 7.0);
            }
            PrayerPeriod::Isha => {
                draw_chip_crescent(factory, dc, cx, cy, 3.8, pal.accent, celestial_alpha)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + 5.5,
                            Y: cy + 3.0,
                        },
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    &horizon,
                );
            }
        }
        Ok(())
    }
}

/// Bespoke Developer-widget micro-motif drawn inside the shared 22 DIP halo: a
/// contribution matrix, a star with an orbital arc, a git fork, code brackets, a
/// precision ring, an envelope flight arc or a stacked database cylinder.
///
/// Every shape stays inside the halo box so the chip and flyout hero pockets can host it
/// at any scale. The accent carries the brand hue and a low-alpha ink contour keeps the
/// silhouette legible on the light paper tint, where the accent alone can wash out.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_developer_motif(
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    kind: DevAtmosphereKind,
    pal: crate::widgets::media_ambient::AmbientPalette,
    is_dark: bool,
    body_a: f32,
) -> Result<()> {
    use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1SolidColorBrush};
    // SAFETY: every brush is created and consumed on the caller's live render target.
    unsafe {
        let a = if kind.is_active() {
            body_a
        } else {
            body_a * 0.6
        };
        let accent = color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, a);
        let ink = crate::dock::dynamic_island::SurfaceAtmosphere::ink(is_dark);
        let contour = color_rgba(ink.0, ink.1, ink.2, a * 0.45);
        let accent_brush = dc.CreateSolidColorBrush(&accent, None)?;
        let contour_brush = dc.CreateSolidColorBrush(&contour, None)?;
        // Polyline arc: the render target has no arc primitive, and a ten-segment chord
        // approximation is indistinguishable at 22 DIP with per-primitive antialiasing.
        let arc = |radius: f32, from: f32, to: f32, brush: &ID2D1SolidColorBrush, width: f32| {
            let steps = 10;
            let mut previous = (cx + radius * from.cos(), cy + radius * from.sin());
            for step in 1..=steps {
                let angle = from + (to - from) * step as f32 / steps as f32;
                let point = (cx + radius * angle.cos(), cy + radius * angle.sin());
                dc.DrawLine(
                    Vector2 {
                        X: previous.0,
                        Y: previous.1,
                    },
                    Vector2 {
                        X: point.0,
                        Y: point.1,
                    },
                    brush,
                    width,
                    None,
                );
                previous = point;
            }
        };
        let dot = |x: f32, y: f32, r: f32, brush: &ID2D1SolidColorBrush| -> Result<()> {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
            Ok(())
        };
        let line = |x: f32, y: f32, x2: f32, y2: f32, brush: &ID2D1SolidColorBrush, w: f32| {
            dc.DrawLine(
                Vector2 {
                    X: cx + x,
                    Y: cy + y,
                },
                Vector2 {
                    X: cx + x2,
                    Y: cy + y2,
                },
                brush,
                w,
                None,
            );
        };
        match kind {
            // 3x3 contribution matrix, brightest at the newest cell.
            DevAtmosphereKind::GitHubActivity { .. } => {
                let cell = 3.4;
                let gap = 1.5;
                let span = cell * 3.0 + gap * 2.0;
                for (col, row, level) in [
                    (0, 0, 0.30),
                    (1, 0, 0.55),
                    (2, 0, 0.42),
                    (0, 1, 0.62),
                    (1, 1, 0.92),
                    (2, 1, 0.48),
                    (0, 2, 0.38),
                    (1, 2, 0.70),
                    (2, 2, 1.0),
                ] {
                    let left = cx - span * 0.5 + col as f32 * (cell + gap);
                    let top = cy - span * 0.5 + row as f32 * (cell + gap);
                    let cell_brush = dc.CreateSolidColorBrush(
                        &color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, a * level),
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        &rrect(left, top, left + cell, top + cell, 0.9),
                        &cell_brush,
                    );
                }
            }
            // Four-point starburst inside a rising orbital arc.
            DevAtmosphereKind::GitHubStars { .. } => {
                for (dx, dy) in [(0.0, -4.6), (3.0, 0.0), (0.0, 4.6), (-3.0, 0.0)] {
                    line(0.0, 0.0, dx, dy, &accent_brush, 1.1);
                }
                for (dx, dy) in [(2.0, -2.0), (2.0, 2.0), (-2.0, 2.0), (-2.0, -2.0)] {
                    line(dx * 0.4, dy * 0.4, dx, dy, &accent_brush, 0.8);
                }
                dot(0.0, 0.0, 1.5, &accent_brush)?;
                arc(7.4, -2.6, 0.55, &contour_brush, 0.9);
                dot(7.4 * 0.55f32.cos(), 7.4 * 0.55f32.sin(), 1.0, &accent_brush)?;
            }
            // Git graph: trunk with a forked, merged branch and three commit nodes.
            DevAtmosphereKind::GitHubPrIssues { .. } => {
                line(-4.2, -5.6, -4.2, 5.6, &accent_brush, 1.2);
                let curve = [
                    (-4.2, 1.4, -1.2, 4.2),
                    (-1.2, 4.2, 3.6, 4.2),
                    (3.6, 4.2, 3.6, -1.2),
                    (3.6, -1.2, 0.4, -4.4),
                    (0.4, -4.4, -4.2, -4.4),
                ];
                for (x, y, x2, y2) in curve {
                    line(x, y, x2, y2, &contour_brush, 1.0);
                }
                dot(-4.2, -4.4, 1.4, &accent_brush)?;
                dot(-4.2, 1.4, 1.4, &accent_brush)?;
                dot(3.6, 1.4, 1.4, &contour_brush)?;
                dot(-4.2, 5.2, 1.1, &accent_brush)?;
            }
            // Angled code brackets with an amber spark.
            DevAtmosphereKind::LeetCode { .. } => {
                line(-3.6, -4.4, -7.0, 0.0, &accent_brush, 1.3);
                line(-7.0, 0.0, -3.6, 4.4, &accent_brush, 1.3);
                line(3.6, -4.4, 7.0, 0.0, &accent_brush, 1.3);
                line(7.0, 0.0, 3.6, 4.4, &accent_brush, 1.3);
                line(1.2, -1.0, -1.2, 1.4, &contour_brush, 1.0);
                dot(0.6, 0.0, 1.5, &accent_brush)?;
                line(1.9, -1.3, 3.4, -2.8, &accent_brush, 0.8);
                line(-1.9, 1.3, -3.4, 2.8, &accent_brush, 0.8);
            }
            // Precision cycle ring with a leading node on the diagonal.
            DevAtmosphereKind::Linear => {
                arc(5.8, 0.55, 2.45, &accent_brush, 1.4);
                arc(5.8, 2.85, 3.55, &contour_brush, 1.0);
                dot(5.8 * 0.55f32.cos(), 5.8 * 0.55f32.sin(), 1.3, &accent_brush)?;
                line(-2.6, 2.6, 1.4, -1.4, &contour_brush, 1.0);
            }
            // Envelope on a flight arc.
            DevAtmosphereKind::Resend => {
                arc(7.0, -2.9, -0.35, &contour_brush, 0.9);
                dot(
                    7.0 * -0.35f32.cos(),
                    7.0 * -0.35f32.sin(),
                    1.0,
                    &accent_brush,
                )?;
                let (left, top, right, bottom) = (cx - 3.2, cy - 0.6, cx + 4.4, cy + 4.6);
                dc.DrawRoundedRectangle(
                    &rrect(left, top, right, bottom, 0.8),
                    &accent_brush,
                    1.1,
                    None,
                );
                line(-3.2, 0.0, 0.6, 2.6, &accent_brush, 1.0);
                line(0.6, 2.6, 4.4, 0.0, &accent_brush, 1.0);
            }
            // Stacked database cylinder.
            DevAtmosphereKind::Supabase => {
                for offset in [-3.6f32, 0.2, 4.0] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: cx,
                                Y: cy + offset,
                            },
                            radiusX: 5.0,
                            radiusY: 1.8,
                        },
                        &accent_brush,
                        1.1,
                        None,
                    );
                }
                line(-5.0, -3.6, -5.0, 4.0, &accent_brush, 1.1);
                line(5.0, -3.6, 5.0, 4.0, &accent_brush, 1.1);
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy - 3.6 },
                        radiusX: 5.0,
                        radiusY: 1.8,
                    },
                    &contour_brush,
                );
            }
        }
        Ok(())
    }
}

/// Bespoke static geometric brand motifs for the three analytics widgets, drawn at the
/// caller's nominal 22 DIP scale (chips draw them 1x, flyout headers 1.5-2x).
///
/// Every motif stays inside a 22 DIP square around `(cx, cy)` so it never collides with
/// chip text or the flyout header title, and it is a pure one-shot vector draw: no timer,
/// phase or per-frame state.
unsafe fn draw_analytics_motif(
    dc: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    kind: AnalyticsAtmosphereKind,
    pal: crate::widgets::media_ambient::AmbientPalette,
    body_a: f32,
) -> Result<()> {
    // SAFETY: all brushes and shapes are used on the caller's live render target.
    unsafe {
        let accent = pal.accent;
        let active = kind.is_active();
        let ink = |alpha: f32| -> Result<windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush> {
            dc.CreateSolidColorBrush(
                &color_rgba(accent.0, accent.1, accent.2, alpha.clamp(0.0, 1.0)),
                None,
            )
        };
        match kind {
            // Rising stepped telemetry bars plus a glowing live-visitor pulse ring.
            AnalyticsAtmosphereKind::Plausible { .. } => {
                let bars = ink(body_a * if active { 0.92 } else { 0.62 })?;
                for (index, height) in [3.8_f32, 6.1, 8.4, 10.6].into_iter().enumerate() {
                    let left = cx - 8.8 + index as f32 * 3.5;
                    let bottom = cy + 6.8;
                    dc.FillRectangle(&rect(left, bottom - height, left + 2.3, bottom), &bars);
                }
                let beacon = Vector2 {
                    X: cx + 6.6,
                    Y: cy - 4.8,
                };
                let ring = ink(body_a * if active { 1.0 } else { 0.55 })?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: beacon,
                        radiusX: 1.5,
                        radiusY: 1.5,
                    },
                    &ring,
                );
                // The second ring only burns while visits are live.
                if active {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: beacon,
                            radiusX: 4.2,
                            radiusY: 4.2,
                        },
                        &ring,
                        0.9,
                        None,
                    );
                }
            }
            // Crisp conversion funnel layers with an upward spark arrow.
            AnalyticsAtmosphereKind::DataFast { .. } => {
                let layer = ink(body_a * if active { 0.9 } else { 0.6 })?;
                let centre = cx - 2.4;
                for (index, half_width) in [4.6_f32, 3.1, 1.6].into_iter().enumerate() {
                    let top = cy - 6.4 + index as f32 * 4.1;
                    dc.FillRectangle(
                        &rect(centre - half_width, top, centre + half_width, top + 2.9),
                        &layer,
                    );
                }
                let spark = ink(body_a)?;
                dc.DrawLine(
                    Vector2 {
                        X: cx + 4.3,
                        Y: cy + 6.6,
                    },
                    Vector2 {
                        X: cx + 8.0,
                        Y: cy - 6.2,
                    },
                    &spark,
                    1.2,
                    None,
                );
                // Chevron head keeps the arrow crisp at chip resolution.
                for (dx, dy) in [(-3.0_f32, 2.6_f32), (0.0, 3.4)] {
                    dc.DrawLine(
                        Vector2 {
                            X: cx + 8.0,
                            Y: cy - 6.2,
                        },
                        Vector2 {
                            X: cx + 8.0 - dx,
                            Y: cy - 6.2 + dy,
                        },
                        &spark,
                        1.2,
                        None,
                    );
                }
            }
            // Interlocking short-link chain rings plus an orbital click-trajectory node.
            AnalyticsAtmosphereKind::Dub { .. } => {
                let ring = ink(body_a * if active { 0.95 } else { 0.62 })?;
                for (dx, dy) in [(-3.1_f32, 1.7_f32), (1.7, -1.7)] {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: cx + dx,
                                Y: cy + dy,
                            },
                            radiusX: 3.4,
                            radiusY: 3.4,
                        },
                        &ring,
                        1.1,
                        None,
                    );
                }
                // Orbital trajectory out of the link pair towards the clicked node.
                let trail = ink(body_a * 0.7)?;
                dc.DrawLine(
                    Vector2 {
                        X: cx + 3.6,
                        Y: cy - 3.4,
                    },
                    Vector2 {
                        X: cx + 7.4,
                        Y: cy - 6.4,
                    },
                    &trail,
                    0.9,
                    None,
                );
                let node = ink(body_a)?;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: cx + 7.6,
                            Y: cy - 6.6,
                        },
                        radiusX: if active { 1.6 } else { 1.2 },
                        radiusY: if active { 1.6 } else { 1.2 },
                    },
                    &node,
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn todo_badge_never_duplicates_or_overlaps_the_title() {
    assert_eq!(todo_badge_bounds(184.0, false, 69.0), None);
    assert_eq!(todo_badge_bounds(92.0, true, 56.0), None);
    let (left, right) = todo_badge_bounds(184.0, true, 56.0).unwrap();
    assert!(left - 8.0 >= 30.0 + 40.0 && right <= 184.0);
}

#[test]
fn email_badge_distinguishes_unknown_from_zero() {
    assert_eq!(email_count_label(None), "—");
    assert_eq!(email_count_label(Some(0)), "0");
    assert_eq!(email_count_label(Some(14)), "14");
}

#[cfg(test)]
#[test]
fn dock_clock_beside_width_accommodates_localized_date_and_time() {
    for (time_w, date_w) in [(32.0, 28.0), (44.0, 76.0), (100.0, 125.0)] {
        let width = dock_clock_beside_min_width(time_w, date_w);
        let time_w = time_w.max(40.0);
        for (first, second) in [(time_w, date_w), (date_w, time_w)] {
            let (first_right, divider, second_left) = dock_clock_beside_columns(first);
            assert!(first_right - 28.0 >= first);
            assert!(first_right < divider && divider < second_left);
            assert!(width - DOCK_CLOCK_RIGHT_PAD - second_left >= second);
        }
    }
}

#[cfg(test)]
#[test]
fn dock_weather_width_accommodates_localized_labels_and_temperature_range() {
    use crate::widgets::registry::weather_width_for_content;
    use crate::widgets::{WeatherKind, weather_show_range};

    let spec = WidgetChipSpec::Weather {
        sky_time: crate::dock::dynamic_island::SkyTime::default(),
        available: true,
        icon_only: false,
        icon_color: (0, 0, 0),
        kind: WeatherKind::Cloudy,
        temp: "6°C".into(),
        place: "苏州".into(),
        condition: "局部多云".into(),
        today_range: Some("12°C / -3°C".into()),
    };
    let measure = |text: &str, _size: f32, _bold: bool| match text {
        "6°C" => 32.0,
        "苏州" => 22.0,
        "局部多云" => 40.0,
        _ => 55.0,
    };
    let compact = weather_width_for_content(&spec, 120.0, measure);
    assert!(compact > 120.0);
    assert!(compact - 8.0 - (8.0 + 26.0 + 6.0 + 32.0 + 5.0) >= 40.0);
    assert!(!weather_show_range(compact));

    let full = weather_width_for_content(&spec, 196.0, measure);
    assert!(weather_show_range(full));
    assert!(full - (55.0 + 18.0) - (8.0 + 26.0 + 6.0 + 32.0 + 5.0) >= 40.0);
    assert!(!weather_show_range(weather_width_for_content(
        &spec,
        120.0,
        |_, _, _| 200.0
    )));
}

#[cfg(test)]
mod vertical_icon_tests {
    use super::*;

    #[test]
    fn vertical_widget_icons_match_the_figma_catalog() {
        for (id, expected, scale, style) in [
            (
                "quicknotes",
                "IconEdit",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "todo",
                "IconCheck",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "filedrop",
                "IconFolder",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "clipboardhistory",
                "IconDuplicate",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "currency",
                "IconRotate",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "crypto",
                "IconZap",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "stockmarket",
                "IconStockCandles",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "githubactivity",
                "IconGitHub",
                LucideScale::ThreeQuarter,
                LucideStyle::Fill,
            ),
            (
                "gitstatus",
                "IconTerminal",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
            (
                "email",
                "IconBell",
                LucideScale::ThreeQuarter,
                LucideStyle::Outline,
            ),
        ] {
            let Some(WidgetIcon::Lucide {
                name,
                scale: actual_scale,
                style: actual_style,
            }) = vertical_widget_icon(id)
            else {
                panic!("missing vertical Figma icon for {id}");
            };
            assert_eq!(name, expected);
            assert_eq!(actual_scale, scale);
            assert_eq!(actual_style, style);
            assert!(design::icons::lucide(name).is_some());
        }
        assert_eq!(vertical_widget_icon("clock"), None);
    }

    #[test]
    fn vertical_market_cards_follow_figma_value_rows() {
        let currency = WidgetChipSpec::Currency {
            pair: "EUR/USD".into(),
            rate: Some("42.5".into()),
            change: Some("+0.2%".into()),
            change_positive: true,
            stale: false,
            status: "Unavailable".into(),
        };
        let (_, _, primary, secondary, _) = vertical_widget_summary("currency", &currency, false);
        assert_eq!(primary, "42.5");
        assert_eq!(secondary, "");

        let pill = quote_pill(&currency).expect("currency pill");
        assert!(pill.delta.is_none());
        let crypto = WidgetChipSpec::Crypto {
            icon: WidgetIcon::Glyph(0),
            symbol: "BTC".into(),
            pair: "BTC/USD".into(),
            price: Some("92.5k".into()),
            change: Some("+1.2%".into()),
            period: "24h".into(),
            change_positive: true,
            stale: false,
            status: "Unavailable".into(),
        };
        let (_, _, primary, secondary, _) = vertical_widget_summary("crypto", &crypto, false);
        assert_eq!(primary, "92.5k");
        assert_eq!(secondary, "");
        assert_eq!(vertical_primary_font_size("crypto"), 9.0);

        let pill = quote_pill(&crypto).expect("crypto pill");
        assert!(pill.icon.is_some());
        let stock = WidgetChipSpec::StockMarket {
            icon: WidgetIcon::Glyph(0),
            symbol: "AAPL".into(),
            price: Some("425".into()),
            change: Some("+1.2%".into()),
            change_positive: true,
            freshness: Some("Del-15".into()),
            stale: false,
            status: "Unavailable".into(),
        };
        let (_, _, primary, secondary, _) = vertical_widget_summary("stockmarket", &stock, false);
        assert_eq!(primary, "425");
        assert_eq!(secondary, "Del-15");
        assert_eq!(vertical_primary_font_size("stockmarket"), 12.0);
    }
}
