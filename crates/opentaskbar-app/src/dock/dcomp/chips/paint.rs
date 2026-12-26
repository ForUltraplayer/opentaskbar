#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use super::squeeze::Squeeze;
use crate::dock::dcomp::*;
use crate::dock::dynamic_island::{AnalyticsAtmosphereKind, DevAtmosphereKind, SurfaceAtmosphere};
use crate::widgets::{
    STOPWATCH_TEXT_GAP_DIPS, STOPWATCH_TEXT_LEFT_DIPS, TIMED_CHIP_BUTTON_INSET_DIPS,
    TIMED_CHIP_BUTTON_MAX_DIPS, stats_column_layout, stats_row_layout, weather_show_range,
};
pub use opentaskbar_ui::atmosphere_motif::{
    draw_atmosphere_motif, draw_atmosphere_motif_scaled, draw_atmosphere_motif_with_progress,
    fill_radial_glow,
};
pub use opentaskbar_ui::chip_spec::ChipPaintData;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1SolidColorBrush,
};

/// Opacity of the line between the pull request and issue counts.
const PR_ISSUES_DIVIDER_ALPHA: f32 = 0.6;

/// The line between the two counts, a step quieter than the shared chip divider.
/// High contrast keeps the shared divider unchanged.
fn pr_issues_divider_color(shared: D2D1_COLOR_F, high_contrast: bool) -> D2D1_COLOR_F {
    if high_contrast {
        shared
    } else {
        D2D1_COLOR_F {
            a: PR_ISSUES_DIVIDER_ALPHA,
            ..shared
        }
    }
}

#[derive(Debug, PartialEq)]
struct WeatherCompactPillLayout {
    temp_l: f32,
    temp_r: f32,
    info_l: f32,
    info_r: f32,
    range_l: f32,
    range_r: f32,
    show_condition: bool,
}

/// Allocate single-row compact pill slots for the Dynamic Island weather chip:
/// keep the full Hi/Lo range readable (including negative values) and drop the
/// trailing condition text before clipping the city name.
fn weather_compact_pill_layout(
    width_dips: f32,
    temp_w: f32,
    place_w: f32,
    summary_w: f32,
    range_w: f32,
) -> WeatherCompactPillLayout {
    let temp_l = 26.0;
    let clamped_temp_w = temp_w.clamp(28.0, 60.0);
    let temp_r = temp_l + clamped_temp_w + 2.0;
    let right_pad = 6.0;
    let gap = 6.0;
    let info_l = temp_r + 4.0;
    let has_range = range_w > 0.0;
    let range_r = (width_dips - right_pad).max(info_l + 24.0);
    let min_city_slot = place_w.clamp(24.0, 44.0);
    let max_range_w = (range_r - info_l - gap - min_city_slot).max(0.0);
    let eff_range_w = if has_range {
        range_w.min(max_range_w.max(range_w.min(width_dips * 0.45)))
    } else {
        0.0
    };
    let range_l = if has_range {
        (range_r - eff_range_w)
            .max(info_l + gap + 24.0)
            .min(range_r)
    } else {
        range_r
    };
    let info_r = if has_range {
        (range_l - gap).max(info_l + 24.0).min(range_l)
    } else {
        range_r
    };
    let show_condition = summary_w > 0.0 && summary_w <= (info_r - info_l) + 0.5;
    WeatherCompactPillLayout {
        temp_l,
        temp_r,
        info_l,
        info_r,
        range_l,
        range_r,
        show_condition,
    }
}

/// Brand color for Developer & Analytics marks on Dock chrome (`dock-chips-v4.html`).
pub(super) fn island_dev_brand_color(
    icon: crate::widgets::IslandDevIcon,
    pal: &design::Palette,
) -> Rgb {
    use crate::widgets::IslandDevIcon as Icon;
    match icon {
        Icon::Star => pal.warning,
        Icon::GitBranch => (0xf0, 0x50, 0x32),
        Icon::Linear => (0x5e, 0x6a, 0xd2),
        Icon::Supabase => pal.success,
        Icon::LeetCode => pal.warning,
        Icon::Plausible => (0x58, 0x50, 0xec),
        Icon::DataFast => pal.widget_blue,
        Icon::Resend | Icon::Dub => pal.text_primary,
        Icon::GitHub | Icon::PullRequest | Icon::Issue => pal.text_secondary,
        Icon::Twitch | Icon::Kick | Icon::YouTube | Icon::Instagram | Icon::X => {
            // Text is light on a dark theme.
            let dark = design::tokens::Rgba::from_rgb(
                pal.text_primary.0,
                pal.text_primary.1,
                pal.text_primary.2,
            )
            .luminance()
                > 0.25;
            crate::widgets::ai_provider_color_for_theme(social_icon_id(icon), dark)
        }
    }
}

/// Widget whose brand mark and colour a social icon shares.
fn social_icon_id(icon: crate::widgets::IslandDevIcon) -> &'static str {
    use crate::widgets::IslandDevIcon as Icon;
    match icon {
        Icon::Twitch => "social_twitch",
        Icon::Kick => "social_kick",
        Icon::Instagram => "social_instagram",
        Icon::X => "social_x",
        _ => "social_youtube",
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
        Icon::Twitch | Icon::Kick | Icon::YouTube | Icon::Instagram | Icon::X => {
            design::brand_paths::brand_path_data(social_icon_id(icon))
                .unwrap_or(design::brand_paths::GITHUB_PR_PATH)
        }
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
    #[allow(dead_code)]
    icon: Option<&'a WidgetIcon>,
}

fn quote_pill(spec: &WidgetChipSpec) -> Option<IslandQuotePill<'_>> {
    match spec {
        WidgetChipSpec::Crypto {
            icon,
            symbol,
            price,
            change,
            status,
            ..
        }
        | WidgetChipSpec::StockMarket {
            icon,
            symbol,
            price,
            change,
            status,
            ..
        } => Some(IslandQuotePill {
            ticker: symbol,
            value: price.as_deref().unwrap_or(status),
            delta: change.as_deref(),
            icon: Some(icon),
        }),
        WidgetChipSpec::Currency {
            pair,
            rate,
            change,
            status,
            ..
        } => Some(IslandQuotePill {
            ticker: pair,
            value: rate.as_deref().unwrap_or(status),
            delta: change.as_deref(),
            icon: None,
        }),
        _ => None,
    }
}

/// Finance price candidates from most to least precise (`51,2074` → `51,20`
/// → `51,2` → `51`), used only when a compact chip must fit the pair label
/// and the delta together. Whole-number values yield a single entry.
fn finance_price_variants(text: &str) -> Vec<String> {
    let mut out = vec![text.to_owned()];
    let Some(pos) = text.rfind([',', '.']) else {
        return out;
    };
    let fraction = text.len() - pos - 1;
    for keep in [2usize, 1, 0] {
        if keep >= fraction {
            continue;
        }
        let candidate = if keep == 0 {
            text[..pos].to_owned()
        } else {
            text[..pos + 1 + keep].to_owned()
        };
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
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
    // Vertical cells keep their own compact layout, whatever the chip look is.
    let spec = spec.unstyled();
    let pal = design::active_palette(is_dark);
    let default_icon = match id {
        "clock" => WidgetIcon::Glyph(0xE823),
        "worldclock" => WidgetIcon::Glyph(0xE774),
        "weather" => WidgetIcon::Glyph(0xE753),
        "currency" => WidgetIcon::Glyph(0xE8D4),
        "crypto" => WidgetIcon::Glyph(0xE945),
        "stockmarket" => WidgetIcon::Glyph(0xE9D9),
        "prayer" => WidgetIcon::Glyph(0xE708),
        "dayprogress" => WidgetIcon::Glyph(0xE916),
        "weekprogress" => WidgetIcon::Glyph(0xE8C0),
        "monthprogress" => WidgetIcon::Glyph(0xE8BF),
        "yearprogress" => WidgetIcon::Glyph(0xE81E),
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
        "awake" => WidgetIcon::Glyph(crate::widgets::awake::AWAKE_GLYPH),
        "dev_plausible" => WidgetIcon::Glyph(0xE9D2),
        "dev_datafast" => WidgetIcon::Glyph(0xE9F9),
        "dev_dub" => WidgetIcon::Glyph(0xE71B),
        "social_youtube" => WidgetIcon::Glyph(0xE714),
        "powermode" => WidgetIcon::Glyph(0xEC4A),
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
        WidgetChipSpec::Weather {
            icon_color, kind, ..
        } => (
            WidgetIcon::Glyph(crate::widgets::weather_icon_glyph_at(
                *kind,
                spec.atmosphere()
                    .is_some_and(SurfaceAtmosphere::is_clear_night),
            )),
            *icon_color,
        ),
        WidgetChipSpec::Awake { mood, .. } => (
            default_icon.clone(),
            crate::widgets::awake::chip_icon_color(*mood, is_dark),
        ),
        WidgetChipSpec::PowerMode { available, .. } => (
            default_icon.clone(),
            if *available {
                pal.accent
            } else {
                pal.text_secondary
            },
        ),
        _ => (default_icon.clone(), pal.widget_accent),
    };
    let icon = if let Some(icon) = vertical_widget_icon(id) {
        color = pal.text_primary;
        icon
    } else {
        icon
    };
    let unavailable = || loc::t(loc::Key::SystemDataUnavailable).to_owned();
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
            ..
        } => (percent.clone(), unit.clone(), Some(*ratio)),
        WidgetChipSpec::Timed {
            is_focus,
            running,
            text,
        } => (
            text.clone(),
            if *running {
                loc::t(loc::Key::WidgetDetailRunning).to_owned()
            } else if *is_focus {
                loc::t(loc::Key::WidgetDetailPaused).to_owned()
            } else {
                String::new()
            },
            None,
        ),
        WidgetChipSpec::SystemStats { columns, .. } => columns.first().map_or_else(
            || (unavailable(), String::new(), None),
            |column| {
                (
                    column.value_text.clone(),
                    column.label.to_owned(),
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
                loc::t(loc::Key::WidgetDetailNoBattery).to_owned()
            },
            if *charging {
                loc::t(loc::Key::Charging).to_owned()
            } else {
                String::new()
            },
            (*present).then_some(*percent as f32 / 100.0),
        ),
        WidgetChipSpec::Bluetooth { devices, .. } => {
            let order = opentaskbar_ui::chip_spec::bluetooth_priority_order(devices);
            order.first().and_then(|&idx| devices.get(idx)).map_or_else(
                || (unavailable(), String::new(), None),
                |dev| {
                    use opentaskbar_ui::chip_spec::WirelessChipState;
                    // Correction #1: accent for normal, emerald ONLY for charging.
                    color = match dev.state {
                        WirelessChipState::Charging => pal.success,
                        WirelessChipState::Low => pal.warning,
                        WirelessChipState::Critical => pal.danger_fg,
                        WirelessChipState::Sleeping | WirelessChipState::Disconnected => {
                            pal.text_secondary
                        }
                        WirelessChipState::Normal => pal.accent,
                    };
                    let pct = match dev.state {
                        WirelessChipState::Disconnected => "–".to_owned(),
                        WirelessChipState::Sleeping => {
                            format!("~{}", crate::widgets::format_percent(dev.percent))
                        }
                        WirelessChipState::Low => {
                            format!("△ {}", crate::widgets::format_percent(dev.percent))
                        }
                        WirelessChipState::Critical => {
                            format!("! {}", crate::widgets::format_percent(dev.percent))
                        }
                        WirelessChipState::Charging => {
                            format!("⚡ {}", crate::widgets::format_percent(dev.percent))
                        }
                        WirelessChipState::Normal => crate::widgets::format_percent(dev.percent),
                    };
                    (
                        pct,
                        crate::widgets::telemetry::bluetooth_kind_label(dev.kind).clone(),
                        (dev.state != WirelessChipState::Disconnected)
                            .then_some(dev.percent as f32 / 100.0),
                    )
                },
            )
        }
        WidgetChipSpec::Storage { drives, .. } => drives.first().map_or_else(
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
        WidgetChipSpec::ScreenTime {
            style,
            total,
            secondary,
            ..
        } => {
            if *style == opentaskbar_core::settings::ScreenTimeChipStyle::Remaining
                && !secondary.is_empty()
            {
                (
                    secondary.to_string(),
                    loc::t(loc::Key::WidgetScreenTime).to_owned(),
                    None,
                )
            } else {
                (
                    total.to_string(),
                    if secondary.is_empty() {
                        loc::t(loc::Key::WidgetScreenTime).to_owned()
                    } else {
                        secondary.to_string()
                    },
                    None,
                )
            }
        }
        WidgetChipSpec::Audio { volume, muted } => (
            crate::widgets::format_percent(*volume),
            if *muted {
                loc::t(loc::Key::WidgetDetailMuted).to_owned()
            } else {
                String::new()
            },
            Some(*volume as f32 / 100.0),
        ),
        WidgetChipSpec::QuickSettings { .. } => spec.details_lines().first().map_or_else(
            || (unavailable(), String::new(), None),
            |(label, value)| (value.clone(), label.clone(), None),
        ),
        WidgetChipSpec::Screenshot { .. } => (
            loc::t(loc::Key::WidgetScreenshot).to_owned(),
            String::new(),
            None,
        ),
        WidgetChipSpec::AiDual { .. }
        | WidgetChipSpec::AiStyled { .. }
        | WidgetChipSpec::Styled { .. }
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
                ((*sign_in_label).to_owned(), String::new(), None)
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
            (text, loc::t(loc::Key::WidgetBrightness).to_owned(), ratio)
        }
        WidgetChipSpec::PowerMode {
            mode,
            label,
            available,
            ..
        } => (
            if *available {
                label.to_string()
            } else {
                unavailable()
            },
            loc::t(loc::Key::WidgetPowerMode).to_owned(),
            available.then_some(mode.gauge_ratio()),
        ),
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
            Some(rem) => (rem.clone(), (*label).to_owned(), None),
            None => ((*label).to_owned(), String::new(), None),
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
            loc::t(loc::Key::WidgetKick).to_owned(),
            None,
        ),
        WidgetChipSpec::Twitch { label, .. } => (
            label.clone(),
            loc::t(loc::Key::WidgetTwitch).to_owned(),
            None,
        ),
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
        loc::t(loc::Key::CalendarFullDateFormat.args(&[weekday, date]))
    }
}

fn stable_clock_time(time: &str) -> String {
    time.chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect()
}

const DOCK_CLOCK_PAD: f32 = 9.0;

// Center the whole glyph + label group even when a layout minimum leaves slack.
fn clock_inset(width: f32, content: f32) -> f32 {
    ((width - content) * 0.5).max(0.0)
}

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
    (date_left + date_w + DOCK_CLOCK_PAD).max(126.0)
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
    ISLAND_CLOCK_CONTENT_LEFT + time_w + date_column + ISLAND_CLOCK_RIGHT_PAD
}

/// Dock chip width for the Keep Awake chip: exact measured content width plus
/// equal left and right side padding so OFF, timed ON and unlimited ON each
/// have zero dead space or trailing slack.
fn dock_awake_width_for(mood: crate::widgets::CaffeineMood, text_width: f32, height: f32) -> f32 {
    crate::widgets::awake::chip_width_for(mood, text_width, height)
}

#[cfg(test)]
std::thread_local! {
    static TEST_SYSTEM_COLORS: std::cell::Cell<Option<(Rgb, Rgb)>> =
        const { std::cell::Cell::new(None) };
}

/// Clears the test colours on drop, so a failed assertion cannot leave them set.
#[cfg(test)]
struct TestSystemColors;

#[cfg(test)]
impl TestSystemColors {
    fn set(pair: Option<(Rgb, Rgb)>) -> Self {
        TEST_SYSTEM_COLORS.set(pair);
        Self
    }
}

#[cfg(test)]
impl Drop for TestSystemColors {
    fn drop(&mut self) {
        TEST_SYSTEM_COLORS.set(None);
    }
}

/// System text/background pair while high contrast is on.
fn chip_system_colors() -> Option<(Rgb, Rgb)> {
    #[cfg(test)]
    if let Some(pair) = TEST_SYSTEM_COLORS.get() {
        return Some(pair);
    }
    crate::platform::win32::forced_window_colors()
}

/// Cards without sky chrome whose painter takes every ink from the system pair in
/// high contrast. `draw_card` lays the matching system background under them. The
/// original cards of the widgets with opt-in styles keep the theme palette.
fn inks_from_system_colors(
    spec: &WidgetChipSpec,
    media: Option<&crate::widgets::MediaChipHint>,
) -> bool {
    use opentaskbar_core::settings::{MediaChipStyle, NetSpeedAppearance, OpenCodeAppearance};
    match spec {
        WidgetChipSpec::PowerMode { .. }
        | WidgetChipSpec::ScreenTime { .. }
        | WidgetChipSpec::Styled { .. }
        | WidgetChipSpec::AiStyled { .. } => true,
        WidgetChipSpec::SystemStats { appearance, .. } => !appearance.is_original(),
        WidgetChipSpec::Storage { appearance, .. } => !appearance.is_original(),
        WidgetChipSpec::NetSpeed { appearance, .. } => {
            appearance.resolved() != NetSpeedAppearance::Original
        }
        WidgetChipSpec::AiOpenCode { appearance, .. } => {
            appearance.resolved() != OpenCodeAppearance::Bars
        }
        WidgetChipSpec::Media { .. } => {
            media.is_some_and(|hint| hint.style != MediaChipStyle::Original)
        }
        _ => false,
    }
}

/// Surface key of a vertical cell. It holds what the cell paints instead of the spec: the
/// chip look decides which fields the spec key carries, and a cell shows others.
#[allow(clippy::too_many_arguments)] // mirrors the inputs of the vertical painter
pub(crate) fn write_vertical_surface_key(
    out: &mut String,
    id: &str,
    spec: &WidgetChipSpec,
    (width, height): (f32, f32),
    is_dark: bool,
    (border_rgb, border_width): (Option<Rgb>, f32),
    interaction: WidgetInteraction,
    chrome: ChipChrome,
) {
    use std::fmt::Write as _;
    let (icon, color, primary, secondary, ratio) = vertical_widget_summary(id, spec, is_dark);
    // The bar is at most a few hundred pixels wide.
    let ratio = ratio.map(|ratio| (ratio.clamp(0.0, 1.0) * 200.0).round() as u32);
    let live = spec.dock_live_ambient(true).is_some();
    out.clear();
    let _ = write!(
        out,
        "vertical|{id}|{icon:?}|{color:?}|{primary:?}|{secondary:?}|{ratio:?}|{live}",
    );
    opentaskbar_ui::chip_spec::write_system_colors_key(out, chip_system_colors());
    let _ = write!(
        out,
        "|{width:.1}|{height:.1}|{is_dark}|{border_rgb:?}|{border_width}|{interaction:?}|{chrome:?}",
    );
}

impl DcompEngine {
    /// Rasterizes one chip through `target`. The paint callback only uses
    /// `ID2D1RenderTarget` operations, so the same widget body can draw into a
    /// composition surface or a DIB-backed DC render target (the drag ghost)
    /// without a second widget design system.
    pub(crate) fn draw_chip_to<R>(
        &self,
        target: impl FnOnce(
            &DcompEngine,
            u32,
            u32,
            &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>,
        ) -> Result<R>,
        width: u32,
        height: u32,
        mut paint: impl FnMut(&ID2D1RenderTarget) -> Result<()>,
    ) -> Result<R> {
        target(self, width, height, &mut paint)
    }

    /// Returns a cached DirectWrite layout for `text` shaped with `fmt`.
    ///
    /// Entries keep their own format reference, so the address used as the key
    /// cannot be recycled while any layout is cached. Callers re-apply max
    /// width, height and other layout properties before measuring or drawing,
    /// so one shaped layout serves both and survives repaints.
    pub(crate) fn cached_chip_layout(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
    ) -> Option<IDWriteTextLayout> {
        let key = fmt.as_raw() as usize;
        let mut cache = self.chip_text_layouts.borrow_mut();
        if cache.get_mut(&key).is_none() {
            cache.insert(
                key,
                FormatLayouts {
                    _format: fmt.clone(),
                    layouts: opentaskbar_design::fonts::TextCache::default(),
                },
            );
        }
        let bucket = cache.get_mut(&key)?;
        if let Some(layout) = bucket.layouts.get_mut(text) {
            return Some(layout.clone());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the factory and format are live COM objects owned by this engine.
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide, fmt, 4096.0, 64.0)
                .ok()?
        };
        bucket.layouts.insert(text.to_owned(), layout.clone());
        Some(layout)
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
        // Shares shaped layouts with the draw path: measuring then drawing the
        // same label no longer shapes it twice.
        if let Some(layout) = self.cached_chip_layout(text, fmt) {
            // SAFETY: the layout is a live COM object owned by this engine.
            unsafe {
                let _ = layout.SetMaxWidth(400.0);
                let _ = layout.SetMaxHeight(height.max(16.0));
                let _ = layout.SetTypography(
                    &self.tnum_typo,
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.encode_utf16().count() as u32,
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

    /// Cached wrapper around `measure_chip_text` so unchanged chip labels do not
    /// recreate DirectWrite layouts on every refresh.
    pub(crate) fn measure_cached_chip_text(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        height: f32,
    ) -> Option<f32> {
        self.measure_cached_chip_text_with_mono(text, size, bold, false, height)
    }

    pub(crate) fn measure_cached_chip_text_with_mono(
        &self,
        text: &str,
        size: f32,
        bold: bool,
        mono: bool,
        height: f32,
    ) -> Option<f32> {
        if text.is_empty() {
            return Some(0.0);
        }
        let bucket_key = (
            (size * 16.0).round() as u16,
            bold,
            mono,
            height.max(16.0).round() as u16,
        );
        if let Some(width) = with_chip_text_widths(|cache| {
            cache
                .get_mut(&bucket_key)
                .and_then(|bucket| bucket.get_mut(text))
                .copied()
        })
        .flatten()
        {
            return Some(width);
        }
        let fmt = if mono {
            self.cached_mono_text_format(size).ok()?
        } else {
            self.cached_text_format(size, bold, 1).ok()?
        };
        let width = self.measure_chip_text(text, &fmt, height);
        // Long user-provided strings still get measured in full, but a single
        // outlier must not dominate the retained chip label cache.
        if text.len() > 256 {
            return Some(width);
        }
        let _ = with_chip_text_widths(|cache| {
            if let Some(bucket) = cache.get_mut(&bucket_key) {
                bucket.insert(text.to_owned(), width);
            } else {
                let mut bucket = opentaskbar_design::fonts::TextCache::default();
                bucket.insert(text.to_owned(), width);
                cache.insert(bucket_key, bucket);
            }
        });
        Some(width)
    }

    /// Content-sized width for numeric/count dock and island chips using cached DirectWrite
    /// tabular text metrics so leading and trailing padding stay equal for any count length.
    pub(crate) fn dock_count_chip_width(&self, spec: &WidgetChipSpec) -> Option<f32> {
        spec.count_chip_width_with(|text, base_pt, bold, mono| {
            self.measure_cached_chip_text_with_mono(
                text,
                design::fonts::scaled_size(base_pt),
                bold,
                mono,
                38.0,
            )
        })
    }

    /// Keep at least enough width for the fonts and columns used by the dock clock.
    pub(crate) fn dock_clock_min_width(&self, spec: &WidgetChipSpec) -> Option<f32> {
        if let Some(styled_w) = super::clock_styles::dock_clock_style_min_width(self, spec) {
            return Some(styled_w);
        }
        let WidgetChipSpec::Clock {
            layout,
            time,
            date,
            weekday,
            font,
            ..
        } = spec
        else {
            return None;
        };
        let family = font.as_deref();
        let measure = |text: &str, size: f32, bold: bool| {
            self.measure_cached_chip_text_for_family(text, size, bold, family, 38.0)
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
            return Some((38.0 + time_w.max(date_w)).max(106.0));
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
        if let WidgetChipSpec::Weather {
            available: false,
            condition,
            ..
        } = spec
            && let Some(w) = self.measure_cached_chip_text(
                condition,
                design::fonts::scaled_size(11.0),
                false,
                38.0,
            )
        {
            return 40.0 + w;
        }
        crate::widgets::registry::weather_width_for_content(spec, base_width, |text, size, bold| {
            self.measure_cached_chip_text(text, size, bold, 38.0)
                .unwrap_or(0.0)
        })
    }

    /// Width that lets the finance chip's profit/loss delta actually fit:
    /// mirrors `draw_finance_chip` layout (logo, symbol, price, delta).
    /// The static descriptor width drops the delta via its fit check
    /// whenever the pair/price text runs long, hiding the change entirely.
    pub(crate) fn dock_finance_width(&self, spec: &WidgetChipSpec, base_width: f32) -> f32 {
        let measure = |text: &str, size: f32, bold: bool| {
            self.measure_cached_chip_text(text, design::fonts::scaled_size(size), bold, 38.0)
                .unwrap_or(0.0)
        };
        let (symbol, price, delta): (&str, Option<&str>, Option<&str>) = match spec {
            WidgetChipSpec::Currency {
                pair,
                rate,
                change,
                stale,
                status,
                ..
            } => (
                pair,
                rate.as_deref(),
                if *stale {
                    Some(status.as_str())
                } else {
                    change.as_deref()
                },
            ),
            WidgetChipSpec::Crypto {
                symbol,
                price,
                change,
                ..
            }
            | WidgetChipSpec::StockMarket {
                symbol,
                price,
                change,
                ..
            } => (symbol, price.as_deref(), change.as_deref()),
            _ => return base_width,
        };
        let Some(price) = price else {
            return base_width;
        };
        // Logo slot (16) + gaps (7 after logo, 6 before price, 6 before
        // delta) + pads, mirroring `draw_finance_chip`.
        let mut needed = 10.0 + 16.0 + 7.0 + 1.0 + 6.0 + 11.0;
        needed += measure(symbol, 12.0, true);
        needed += measure(price, 12.0, false) + 2.0;
        if let Some(delta) = delta.filter(|d| !d.is_empty()) {
            needed += 6.0 + measure(delta, 11.0, true) + 2.0;
        }
        base_width.max(needed)
    }

    /// Measures the Keep Awake chip width for an explicit `(mood, text)` pair
    /// using the exact DirectWrite format `draw_productivity_chip` paints with.
    pub(crate) fn dock_awake_width_for_text(
        &self,
        mood: crate::widgets::CaffeineMood,
        text: &str,
        height: f32,
        fallback: f32,
    ) -> f32 {
        let Ok(fmt) =
            self.cached_text_format(design::fonts::scaled_size(12.5).min(12.5 * 1.25), true, 1)
        else {
            return fallback;
        };
        dock_awake_width_for(mood, self.measure_chip_text(text, &fmt, 40.0), height)
    }

    /// Dock chip width for the Keep Awake chip: exact content width plus equal
    /// side padding for OFF (icon + label + switch) and ON (icon + duration / `∞`).
    pub(crate) fn dock_awake_width(
        &self,
        spec: &WidgetChipSpec,
        base_width: f32,
        height: f32,
    ) -> f32 {
        let WidgetChipSpec::Awake {
            mood,
            label,
            remaining,
            ..
        } = spec
        else {
            return base_width;
        };
        let text = if mood.is_active() {
            remaining.as_deref().unwrap_or(*label)
        } else {
            *label
        };
        self.dock_awake_width_for_text(*mood, text, height, base_width)
    }

    /// Width at which the dock paints `spec` whole, for a preview built from the spec alone.
    /// `width` is the descriptor width, kept by chips of a fixed width.
    pub(crate) fn preview_chip_width(&self, spec: &WidgetChipSpec, width: f32, height: f32) -> f32 {
        if let Some(measured) = self.live_pill_width(spec) {
            return measured.max(160.0);
        }
        match spec {
            WidgetChipSpec::Clock { .. } => self.dock_clock_min_width(spec).unwrap_or(width),
            WidgetChipSpec::Weather { .. } => self.dock_weather_width(spec, width),
            WidgetChipSpec::Currency { .. }
            | WidgetChipSpec::Crypto { .. }
            | WidgetChipSpec::StockMarket { .. } => self.dock_finance_width(spec, width),
            WidgetChipSpec::Awake { .. } => self.dock_awake_width(spec, width, height),
            WidgetChipSpec::AiBalance {
                name, value_text, ..
            } => {
                if let (Ok(fmt_name), Ok(fmt_val)) = (
                    self.cached_text_format(design::fonts::scaled_size(12.0), true, 1),
                    self.cached_text_format(design::fonts::scaled_size(12.0), true, 1),
                ) {
                    let needed = 32.0
                        + self.measure_chip_text(name, &fmt_name, height)
                        + 16.0
                        + self.measure_chip_text(value_text, &fmt_val, height)
                        + 14.0;
                    width.max(needed.ceil())
                } else {
                    width
                }
            }
            WidgetChipSpec::IslandDevPill {
                primary, secondary, ..
            } => {
                if let (Ok(pri_fmt), Ok(sec_fmt)) = (
                    self.cached_text_format(design::fonts::scaled_size(12.0), true, 1),
                    self.cached_text_format(design::fonts::scaled_size(11.0), true, 1),
                ) {
                    let pri_w = self.measure_chip_text(primary, &pri_fmt, height);
                    let sec_w = secondary.as_deref().map_or(0.0, |s| {
                        opentaskbar_ui::chip_spec::DEV_PILL_SEC_GAP
                            + self.measure_chip_text(s, &sec_fmt, height)
                    });
                    width.max((32.0 + pri_w + sec_w + 14.0).ceil())
                } else {
                    width
                }
            }
            WidgetChipSpec::Analytics {
                label, value_text, ..
            } => {
                let short_name = label.split(" · ").next().unwrap_or(label).trim();
                if let (Ok(pri_fmt), Ok(sec_fmt)) = (
                    self.cached_text_format(design::fonts::scaled_size(12.0), true, 1),
                    self.cached_text_format(design::fonts::scaled_size(11.0), true, 1),
                ) {
                    let pri_w = self.measure_chip_text(short_name, &pri_fmt, height);
                    let sec_w = opentaskbar_ui::chip_spec::DEV_PILL_SEC_GAP
                        + self.measure_chip_text(value_text, &sec_fmt, height);
                    width.max((32.0 + pri_w + sec_w + 14.0).ceil())
                } else {
                    width
                }
            }
            _ => self.dock_count_chip_width(spec).unwrap_or(width),
        }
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
                font,
                ..
            } => {
                let family = font.as_deref();
                let measure_clock = |text: &str, size: f32, bold: bool| {
                    let fmt = self
                        .cached_text_format_for_family(
                            design::fonts::scaled_size(size),
                            bold,
                            1,
                            family,
                        )
                        .ok()?;
                    Some(self.measure_chip_text(text, &fmt, 38.0))
                };
                let steady_time = stable_clock_time(time);
                if *layout == opentaskbar_core::settings::ClockDateLayout::Below && !date.is_empty()
                {
                    let label = clock_stacked_date_label(date, weekday);
                    let fmt = self
                        .cached_text_format_for_family(
                            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
                            true,
                            1,
                            family,
                        )
                        .ok()?;
                    let time_w = self.measure_chip_text(&steady_time, &fmt, 38.0);
                    return Some(
                        (37.0 + time_w.max(measure_clock(&label, 10.0, false)?)).max(106.0),
                    );
                }
                let date_label = island_clock_date_label(date, weekday);
                let time_size = if date.is_empty() { 15.0 } else { 14.0 };
                let time_w = measure_clock(&steady_time, time_size, true)?;
                let date_w = measure_clock(&date_label, 12.0, false)?;
                Some(island_clock_row_width(time_w, date_w))
            }
            WidgetChipSpec::DayProgress { mode, .. } => {
                Some(crate::widgets::period_progress_width_dips(*mode))
            }
            _ => None,
        }
    }

    /// Paints the narrow portrait card used by the left and right dock strips
    /// over an arbitrary render target (reused `OwnedSurface` on the dock, or a DIB for the drag ghost).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_vertical_widget_chip_surface<R>(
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
        skin: impl Into<ChipSkin>,
        target: impl FnOnce(
            &DcompEngine,
            u32,
            u32,
            &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>,
        ) -> Result<R>,
    ) -> Result<R> {
        let ChipSkin { chrome, glass } = skin.into();
        let (default_icon, color, primary, secondary, ratio) =
            vertical_widget_summary(id, spec, is_dark);
        let has_figma_vertical_icon = matches!(&default_icon, WidgetIcon::Lucide { .. });
        let icon = crate::widgets::widget_icons::resolve_widget_icon(id, settings, default_icon);
        let w_px = surface_px(width_dips, dpi);
        let h_px = surface_px(height_dips, dpi);
        let card_style = ChipCardStyle::resolve_vertical_for_polarity(chrome, is_dark);
        let clock_font = match spec.unstyled() {
            WidgetChipSpec::Clock { font, .. } => font.as_deref(),
            _ => None,
        };
        let primary_format = self.cached_text_format_for_family(
            design::fonts::scaled_size(vertical_primary_font_size(id)),
            true,
            0,
            clock_font,
        )?;
        let secondary_format = self.cached_text_format_for_family(
            design::fonts::scaled_size(9.0),
            false,
            0,
            clock_font,
        )?;
        let palette = design::active_palette(is_dark);
        let live = crate::widgets::LivePlatform::from_widget_id(id);
        let live_active = spec.dock_live_ambient(true).is_some();
        let system_colors = chip_system_colors();
        let color = system_colors.map_or(color, |(ink, _)| ink);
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
        let ink = system_colors
            .map(|(ink, _)| ink)
            .or_else(|| (live.is_some() && live_active).then(|| SurfaceAtmosphere::ink(is_dark)));
        let (text_primary, text_secondary) = ink.map_or((text_primary, text_secondary), |ink| {
            let ink = color_rgba(ink.0, ink.1, ink.2, 1.0);
            (ink, ink)
        });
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

        self.draw_chip_to(target, w_px, h_px, |dc| unsafe {
            let _prev = set_dpi_transform(dc, dpi);
            if live_active {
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
                let card_bounds = rrect(
                    1.0,
                    1.0,
                    width_dips - 1.0,
                    height_dips - 1.0,
                    (card_style.radius(height_dips) - 1.0).max(0.0),
                );
                if let Some((_, background)) = system_colors {
                    let fill = dc.CreateSolidColorBrush(
                        &color_rgba(background.0, background.1, background.2, 1.0),
                        None,
                    )?;
                    dc.FillRoundedRectangle(&card_bounds, &fill);
                } else if let Some(glass) = glass
                    && chrome != ChipChrome::Bare
                {
                    draw_chip_glass(dc, &card_bounds, glass, interaction)?;
                }
            }
            let icon_size = 15.0_f32.min(width_dips * 0.5);
            if let Some(platform) = live {
                let brand = system_colors.map_or_else(
                    || crate::widgets::live_wash(platform, live_active, is_dark).accent,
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
                let line_height = (bottom - top).max(1.0);
                if let Some(layout) = self.cached_chip_layout(text, format) {
                    let _ = layout.SetMaxWidth((width_dips - 2.0).max(1.0));
                    let _ = layout.SetMaxHeight(line_height);
                    // The cached format already carries character trimming with an
                    // ellipsis sign, which the layout inherits.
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
                let (r, g, b) = system_colors.map_or(palette.text_secondary, |(ink, _)| ink);
                let track = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 0.2), None)?;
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
        skin: impl Into<ChipSkin>,
        data: &ChipPaintData,
        target: impl FnOnce(
            &DcompEngine,
            u32,
            u32,
            &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>,
        ) -> Result<R>,
    ) -> Result<R> {
        let skin = skin.into();
        let chrome = skin.chrome;
        // Details of an expanded chip take the inks of the chip they follow.
        let body = spec.body();
        // Bare chrome belongs to the Island. Its text must match the opaque
        // system-colour capsule even for widgets without atmospheric artwork.
        // Media chips can ink their glyphs from the system pair even without
        // atmospheric artwork (high-contrast readability).
        let media_hint = matches!(body, WidgetChipSpec::Media { .. }).then(|| match data {
            ChipPaintData::Media(hint) => hint.clone(),
            _ => crate::widgets::chip_media_hint(),
        });
        let uses_system_colors = chrome == ChipChrome::Bare
            || body.live_ambient().is_some()
            || matches!(
                body,
                WidgetChipSpec::Prayer { .. }
                    | WidgetChipSpec::Clock { .. }
                    | WidgetChipSpec::Weather { .. }
                    | WidgetChipSpec::Kick { .. }
                    | WidgetChipSpec::Twitch { .. }
            )
            || (chrome != ChipChrome::Bare && inks_from_system_colors(body, media_hint.as_ref()));
        let system_colors = uses_system_colors.then(chip_system_colors).flatten();
        self.paint_widget_chip_surface_with_colors(
            spec,
            width_dips,
            height_dips,
            dpi,
            is_dark,
            interaction,
            border_rgb,
            border_width_dips,
            skin,
            data,
            system_colors,
            target,
        )
    }

    /// Paint with the resolved system palette when the host requires it.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::dock::dcomp) fn paint_widget_chip_surface_with_colors<R>(
        &self,
        spec: &WidgetChipSpec,
        width_dips: f32,
        height_dips: f32,
        dpi: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_rgb: Option<Rgb>,
        border_width_dips: f32,
        skin: impl Into<ChipSkin>,
        data: &ChipPaintData,
        system_colors: Option<(Rgb, Rgb)>,
        target: impl FnOnce(
            &DcompEngine,
            u32,
            u32,
            &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>,
        ) -> Result<R>,
    ) -> Result<R> {
        let ChipSkin { chrome, glass } = skin.into();
        // An expanded chip and its details share one card; the chip itself is painted at
        // its own width, so its controls stay where they are clicked.
        let card_width = width_dips;
        let tail = self.chip_tail(spec, (width_dips, height_dips));
        let active_sub = match interaction {
            WidgetInteraction::Idle => None,
            WidgetInteraction::Hovered(sub) | WidgetInteraction::Pressed(sub) => sub,
        };
        let active_tail_button = tail.as_ref().and_then(|layout| {
            let action = opentaskbar_ui::chip_look::TailAction::from_zone(active_sub?)?;
            spec.tail()?.action_bounds(action, layout.width)
        });
        let spec = spec.body();
        let width_dips = tail
            .as_ref()
            .map_or(width_dips, |tail| width_dips - tail.width);
        let pal = design::active_palette_with_border(is_dark, border_rgb);
        let card_style = ChipCardStyle::resolve_for_polarity(chrome, is_dark);
        // A frameless island chip never paints the per-widget card border.
        let border_rgb = if chrome == ChipChrome::Bare {
            None
        } else {
            border_rgb
        };
        let w_px = surface_px(card_width, dpi);
        let h_px = surface_px(height_dips, dpi);
        let live_active = spec.live_ambient().is_some();
        // A colour the user chose for the card replaces the sky behind it.
        let sky = if live_active || glass.is_some() {
            None
        } else {
            spec.atmosphere()
        };
        let has_sky_chrome = matches!(
            spec,
            WidgetChipSpec::Prayer { .. }
                | WidgetChipSpec::Clock { .. }
                | WidgetChipSpec::Weather { .. }
                | WidgetChipSpec::Kick { .. }
                | WidgetChipSpec::Twitch { .. }
        );
        // The media hint is needed by both the ink decision and the Media arm
        // below; the caller supplies the system pair, so it is not resolved here.
        // An arranged Media chip keeps the card of the original one.
        let media_hint =
            matches!(spec.unstyled(), WidgetChipSpec::Media { .. }).then(|| match data {
                ChipPaintData::Media(hint) => hint.clone(),
                _ => crate::widgets::chip_media_hint(),
            });
        let forced_colors = system_colors.is_some();
        let tone = super::ChipTone::new(system_colors);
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
        let track_c = if let Some(((r, g, b), _)) = system_colors {
            color_rgba(r, g, b, 0.30)
        } else if is_dark {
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

        let div_c = system_colors.map_or(
            color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.85),
            |((r, g, b), _)| color_rgba(r, g, b, 0.60),
        );
        let surf_sel_c = if is_dark {
            color_rgba(0xff, 0xff, 0xff, 0.08)
        } else {
            color_rgba(0x00, 0x00, 0x00, 0.05)
        };

        // The details follow whatever the chip painted, also when it returned early.
        let paint_tail = |dc: &ID2D1RenderTarget, origin: &Matrix3x2| -> Result<()> {
            let Some(tail) = tail.as_ref() else {
                return Ok(());
            };
            // SAFETY: `dc` is the live target of this draw call; the marks are painted in
            // chip DIPs from the end of the chip on.
            unsafe {
                dc.SetTransform(&Matrix3x2 {
                    M11: dpi,
                    M12: 0.0,
                    M21: 0.0,
                    M22: dpi,
                    M31: origin.M31 + (width_dips * dpi).round(),
                    M32: origin.M32,
                });
                if let Some(bounds) = active_tail_button {
                    let ink = system_colors.map(|(ink, _)| ink);
                    super::chip_marks::paint_control_highlight(dc, bounds, height_dips, &pal, ink)?;
                }
                self.paint_chip_tail(
                    dc,
                    tail,
                    height_dips,
                    [&fg_p, &fg_s, &track_c, &div_c],
                    (&pal, system_colors.map(|(ink, _)| ink), is_dark),
                )
            }
        };
        let target =
            |engine: &DcompEngine,
             width: u32,
             height: u32,
             paint: &mut dyn FnMut(&ID2D1RenderTarget) -> Result<()>| {
                target(engine, width, height, &mut |dc| {
                    let mut origin = Matrix3x2::identity();
                    // SAFETY: `dc` is the live target of this draw call.
                    unsafe { dc.GetTransform(&mut origin) };
                    paint(dc)?;
                    paint_tail(dc, &origin)
                })
            };
        self.draw_chip_to(target, w_px, h_px, |dc| unsafe {
            let p_brush = dc.CreateSolidColorBrush(&fg_p, None)?;
            let s_brush = dc.CreateSolidColorBrush(&fg_s, None)?;
            let tr_brush = dc.CreateSolidColorBrush(&track_c, None)?;
            let div_brush = dc.CreateSolidColorBrush(&div_c, None)?;
            let surf_sel_b = dc.CreateSolidColorBrush(&surf_sel_c, None)?;
            let _prev = set_dpi_transform(dc, dpi);

            let cy = height_dips * 0.5;
            let card_radius = match chrome {
                ChipChrome::FrostedPill => height_dips.min(card_width) * 0.5,
                ChipChrome::Glass => GLASS_CHIP_RADIUS_DIPS.min(height_dips * 0.5),
                _ => card_style.radius(height_dips),
            };
            let card_bounds = rrect(
                1.0,
                1.0,
                card_width - 1.0,
                height_dips - 1.0,
                card_radius,
            );
            let draw_card = |border: Option<Rgb>| -> Result<()> {
                draw_chip_card(
                    &card_style,
                    dc,
                    card_width,
                    height_dips,
                    is_dark,
                    None,
                    interaction,
                    border,
                    border_width_dips,
                )?;
                // System ink is only readable on the matching system background.
                if chrome != ChipChrome::Bare
                    && !live_active
                    && let Some((_, (r, g, b))) = system_colors
                {
                    let brush = dc.CreateSolidColorBrush(&color_rgba(r, g, b, 1.0), None)?;
                    dc.FillRoundedRectangle(&card_bounds, &brush);
                } else if let Some(glass) = glass
                    && chrome != ChipChrome::Bare
                    && !live_active
                {
                    draw_chip_glass(dc, &card_bounds, glass, interaction)?;
                }
                Ok(())
            };
            let draw_media_card = |hint: &crate::widgets::MediaChipHint| -> Result<()> {
                if !hint.adaptive_backdrop_active || !hint.has_media || forced_colors {
                    return draw_card(border_rgb);
                }
                // Adaptive ambient gradient sits in a dedicated DirectComposition visual
                // behind this foreground surface. Paint a translucent contrast scrim
                // clipped to the exact card radius so text/icons remain crisp at 100%
                // intensity without redrawing the backdrop on foreground updates.
                let r = card_style.radius(height_dips);
                let card_rr = rrect(0.5, 0.5, card_width - 0.5, height_dips - 0.5, r);
                let (scrim_rgb, scrim_alpha) =
                    crate::widgets::media_ambient::adaptive_scrim_for_foreground(pal.text_primary);
                let scrim = color_rgba(scrim_rgb.0, scrim_rgb.1, scrim_rgb.2, scrim_alpha);
                let scrim_b = dc.CreateSolidColorBrush(&scrim, None)?;
                dc.FillRoundedRectangle(&card_rr, &scrim_b);
                if let Some(border) = border_rgb
                    && border_width_dips > 0.0
                {
                    let rim_col = color_rgba(border.0, border.1, border.2, 0.85);
                    let rim_b = dc.CreateSolidColorBrush(&rim_col, None)?;
                    dc.DrawRoundedRectangle(&card_rr, &rim_b, border_width_dips, None);
                }
                draw_chip_overlay(dc, card_width, height_dips, is_dark, interaction)
            };
            let draw_glyph = |glyph: &str, r: D2D_RECT_F, sz: f32, col: Rgb, a: f32| {
                let (col, alpha) = system_colors.map_or((col, a), |(ink, _)| (ink, 1.0));
                draw_fluent_str_d2d(self, dc, glyph, r, sz, col, alpha)
            };
            let draw_brand = |id: &str, r: D2D_RECT_F, col: Rgb| {
                let (col, alpha) = system_colors
                    .filter(|_| chrome == ChipChrome::Bare)
                    .map_or((col, 0.98), |(ink, _)| (ink, 1.0));
                design::brand_paths::draw_brand_logo(&self.d2d_factory, dc, id, r, col, alpha)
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
                    let max_w = (rect.right - rect.left).max(1.0);
                    let max_h = (rect.bottom - rect.top).max(1.0);
                    if let Some(layout) = self.cached_chip_layout(text, fmt) {
                        let _ = layout.SetMaxWidth(max_w);
                        let _ = layout.SetMaxHeight(max_h);
                        // The cached format already carries character trimming with
                        // an ellipsis sign, which the layout inherits.
                        let _ = layout.SetTypography(
                            &tnum_typo,
                            windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: text.encode_utf16().count() as u32,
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
            let measure_mark_text = |text: &str, size: f32, bold: bool| {
                self.measure_cached_chip_text(text, design::fonts::scaled_size(size), bold, 38.0)
                    .unwrap_or(0.0)
            };
            let draw_marks = |layout: &opentaskbar_ui::chip_marks::ChipLayout, logo| {
                self.paint_chip_marks(
                    dc,
                    layout,
                    logo,
                    (width_dips, height_dips),
                    &super::chip_marks::ChipMarkInks {
                        primary: &p_brush,
                        secondary: &s_brush,
                        track: &tr_brush,
                        divider: &div_brush,
                        palette: &pal,
                        system_ink: system_colors.map(|(ink, _)| ink),
                        is_dark,
                        card: &card_bounds,
                        media: media_hint.as_ref().map(|hint| (hint, tone)),
                    },
                    &|text, format, bounds, brush| draw_text(text, format, bounds, brush),
                )
            };
            let draw_centered_text = |text: &str, fmt: &IDWriteTextFormat, rect, brush: &_| {
                draw_text_layout(text, fmt, rect, brush, true);
            };
            let dir = opentaskbar_ui::direction::direction();
            let mspan = |l: f32, r: f32| {
                opentaskbar_ui::direction::mirror_span(dir, 0.0, width_dips, l, r)
            };
            let mrect = |l: f32, t: f32, r: f32, b: f32| {
                let (ml, mr) = mspan(l, r);
                rect(ml, t, mr, b)
            };
            let draw_vdiv_with = |x: f32, h: f32, brush: &ID2D1SolidColorBrush| {
                let top = cy - h * 0.5;
                let (mx, _) = mspan(x, x + 1.0);
                dc.FillRectangle(&rect(mx, top, mx + 1.0, top + h), brush);
            };
            let draw_vdiv = |x: f32, h: f32| draw_vdiv_with(x, h, &div_brush);
            // The same divider on a chip whose content is laid out at another size.
            let draw_vdiv_at = |x: f32, h: f32, fit: Squeeze| {
                let top = (fit.height - h) * 0.5;
                let (mx, _) =
                    opentaskbar_ui::direction::mirror_span(dir, 0.0, fit.width, x, x + 1.0);
                dc.FillRectangle(&rect(mx, top, mx + 1.0, top + h), &div_brush);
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
                let (well_l, well_r) = mspan(8.0, 8.0 + well_sz);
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
                    &rrect(well_l, well_t, well_r, well_t + well_sz, 7.0),
                    &well_b,
                );
                draw_chip_icon(
                    self,
                    &self.d2d_factory,
                    dc,
                    chip.icon,
                    (well_l + well_r) * 0.5,
                    cy,
                    13.5,
                    chip.color,
                )?;
                let tx = 8.0 + well_sz + 7.0;
                let mid = height_dips * 0.50;
                draw_text(
                    chip.primary,
                    chip.primary_format,
                    mrect(tx, (mid - 13.5).max(2.0), width_dips - 8.0, mid + 1.0),
                    &p_brush,
                );
                draw_text(
                    chip.secondary,
                    chip.secondary_format,
                    mrect(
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
                if let Some(id) = spec.empty_quota_provider() {
                    let brand = crate::widgets::ai_provider_color_for_theme(id, is_dark);
                    draw_brand(id,mrect(10.0,cy-8.0,26.0,cy+8.0),brand)?;
                    draw_text("–",&fmt_12_b_l,mrect(32.0,0.0,width_dips-7.0,height_dips),&s_brush);
                    return Ok(());
                }
                match spec {
                WidgetChipSpec::AiDual {
                    provider_id,
                    brand_color,
                    rows,
                    percent,
                    ..
                } => {
                    draw_brand(provider_id, mrect(10.0, cy - 8.0, 26.0, cy + 8.0), brand_color.unwrap_or(pal.text_primary))?;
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
                        draw_text(lbl, &fmt_10_b_l, mrect(rx, y1, lbl_r, y2), &s_brush);
                        if bw >= 4.0 {
                            let (mbl, mbr) = mspan(bl, bl + bw);
                            if let Some(used) = used {
                                draw_bar(dc, mbl, (y1 + y2) * 0.5 - 2.0, mbr - mbl, 4.0, 2.0, percent.bar_ratio(*used), 1.0, &muted_tr, *bar_col, 0.98)?;
                            } else {
                                draw_text("–", &fmt_10_l, rect(mbl, y1, mbr, y2), &s_brush);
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
                            draw_text(&crate::widgets::format_percent(value), &fmt_10_l, mrect(pct_l, y1, reset_l_min, y2), &s_brush);
                        }
                        if let Some((rl, rr)) = reset_span {
                            draw_text(reset_txt, &fmt_10_r, mrect(rl.max(reset_l_min), y1, rr, y2), &p_brush);
                        }
                    }
                }
                WidgetChipSpec::AiStyled {
                    base,
                    appearance,
                    show_reset,
                } => {
                    let Some(view) = opentaskbar_ui::ai_style::AiStyleView::from_spec(base) else {
                        return Ok(());
                    };
                    let layout = opentaskbar_ui::ai_style::layout(
                        &view,
                        *appearance,
                        *show_reset,
                        Some((width_dips, height_dips)),
                        &measure_mark_text,
                    );
                    let brand = view.brand.unwrap_or_else(|| {
                        crate::widgets::ai_provider_color_for_theme(view.provider_id, is_dark)
                    });
                    draw_marks(&layout, Some((view.provider_id, brand)))?;
                }
                WidgetChipSpec::AiOpenCode {
                    columns,
                    appearance,
                    show_reset,
                    compact,
                    ..
                } => {
                    let natural = self.dock_count_chip_width(spec).unwrap_or_else(||crate::widgets::opencode::opencode_width_dips(
                        *appearance,
                        *compact,
                        *show_reset,
                    ));
                    let fit = Squeeze::new(width_dips, height_dips, natural);
                    fit.paint(dc, || self.paint_opencode_chip(
                        dc,
                        columns,
                        *appearance,
                        *show_reset,
                        *compact,
                        fit.width,
                        fit.height,
                        is_dark,
                        tone,
                        &p_brush,
                        &s_brush,
                        &tr_brush,
                        &div_brush,
                        &tnum_typo,
                    ))?;
                }
                WidgetChipSpec::AiCopilot {
                    value_text,
                    meta_text,
                    used,
                    bar_color,
                } => {
                    let brand_col = crate::widgets::ai_provider_color_for_theme("aiusage_copilot", is_dark);
                    draw_brand("aiusage_copilot", mrect(10.0, cy - 8.0, 26.0, cy + 8.0), brand_col)?;
                    draw_vdiv(32.0, 18.0);
                    let tx = 39.0;
                    if let Some(used) = used {
                        let (content_r, bw, reset_span) = ai_copilot_geometry(width_dips);
                        let mid = height_dips * 0.50;
                        draw_text(
                            value_text,
                            &fmt_11_b_l,
                            mrect(tx, (mid - 12.5).max(2.0), content_r, mid + 1.0),
                            &p_brush,
                        );
                        let (mbl, mbr) = mspan(tx, tx + bw);
                        draw_bar(
                            dc,
                            mbl,
                            (mid + 3.5).min(height_dips - 6.0),
                            mbr - mbl,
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
                                mrect(rl, 0.0, rr, height_dips),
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
                        draw_text(status, status_fmt, mrect(tx, 0.0, width_dips - 8.0, height_dips), &s_brush);
                    }
                }
                WidgetChipSpec::AiBalance {
                    credit_ratio,
                    provider_id,
                    name,
                    brand_color,
                    value_text,
                } => {
                    draw_brand(provider_id, mrect(10.0, cy - 8.0, 26.0, cy + 8.0), *brand_color)?;
                    let value_l=(width_dips-10.0-measure_text_w(value_text,&fmt_12_b_l)).max(40.0);
                    draw_text(name,&fmt_12_b_l,mrect(32.0,0.0,value_l-5.0,height_dips),&p_brush);
                    draw_text(value_text,&fmt_12_b_l,mrect(value_l-1.0,0.0,width_dips-7.0,height_dips),&s_brush);
                    if let Some(ratio)=*credit_ratio {draw_chip_ratio(ratio,pal.accent)?;}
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
                        dc.FillRoundedRectangle(&card_bounds, &brush);
                    }
                    draw_atmospheric_chip_backdrop(dc, (width_dips, height_dips), card_radius, sky, dark_sky, interaction)?;
                }
            } else if has_sky_chrome
                && !matches!(spec, WidgetChipSpec::Prayer { .. })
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
                    let fg = design::tokens::Rgba::from_rgb(bg_rgb.0, bg_rgb.1, bg_rgb.2)
                        .best_foreground(None, 4.5);
                    let fg_rgb = (fg.r, fg.g, fg.b);
                    if let Some(p) = path {
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            p,
                            inner,
                            fg_rgb,
                            1.0,
                        );
                    } else {
                        let fg_b =
                            dc.CreateSolidColorBrush(&color_rgba(fg_rgb.0, fg_rgb.1, fg_rgb.2, 1.0), None)?;
                        let fmt_m =
                            self.cached_text_format(design::fonts::scaled_size(8.5), true, 0)?;
                        draw_centered_text(fallback, &fmt_m, logo_r, &fg_b);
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

                let (mut x, right) = (pad_l + logo_sz + 7.0, (width_dips - pad_r).max(pad_l + logo_sz + 19.0));
                let sym_w = measure_text_w(symbol, &fmt_12_b_l);
                if let Some(price_str) = price {
                    let delta_str = delta.filter(|d| !d.is_empty());
                    let delta_w = delta_str.map_or(0.0, |d| measure_text_w(d, &fmt_11_b_r) + 2.0);
                    let delta_gap = if delta_str.is_some() { 6.0 } else { 0.0 };
                    let price_w_small = measure_text_w(price_str, &fmt_10_l) + 2.0;
                    let gap = 6.0_f32;
                    // The profit/loss delta keeps priority: reserve its space first
                    // so overflow compaction cannot hide the change percentage. The
                    // pair label and the price size give way instead.
                    let show_delta =
                        delta_str.is_some() && right - x - delta_w - delta_gap >= 24.0;
                    let price_r = if show_delta {
                        right - delta_w - delta_gap
                    } else {
                        right
                    };
                    // Compaction first trims the price's extra decimals, so the
                    // pair label survives next to the delta instead of vanishing.
                    let mut price_out = std::borrow::Cow::Borrowed(price_str);
                    let mut show_symbol = false;
                    for candidate in finance_price_variants(price_str) {
                        let width = if candidate == price_str {
                            price_w_small
                        } else {
                            measure_text_w(&candidate, &fmt_12_l) + 2.0
                        };
                        if sym_w + 1.0 + gap + width <= price_r - x {
                            show_symbol = true;
                            price_out = std::borrow::Cow::Owned(candidate);
                            break;
                        }
                    }
                    let price_out = price_out.as_ref();
                    if show_symbol {
                        let sym_r = (x + sym_w + 1.0).min(price_r);
                        draw_text(symbol, &fmt_12_b_l, mrect(x, 0.0, sym_r, height_dips), &p_brush);
                        x = (sym_r + gap).min(price_r);
                    }
                    if price_r > x + 4.0 {
                        draw_text(
                            price_out,
                            if measure_text_w(price_out, &fmt_12_l) + 2.0 <= price_r - x {
                                &fmt_12_l
                            } else {
                                &fmt_10_l
                            },
                            mrect(x, 0.0, price_r, height_dips),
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
                            mrect(right - delta_w, 0.0, right, height_dips),
                            &d_brush,
                        );
                    }
                } else {
                    let sym_r = (x + sym_w + 1.0).min(right);
                    draw_text(symbol, &fmt_12_b_l, mrect(x, 0.0, sym_r, height_dips), &p_brush);
                    let status_l = sym_r + 6.0;
                    if right - status_l > 16.0 {
                        draw_text(status, &fmt_11_l, mrect(status_l, 0.0, right, height_dips), &s_brush);
                    }
                }
                Ok(())
            };
            // Shared Developer & Analytics compact pill (`IslandDevPill` + `Analytics` on Dock chrome).
            let draw_dev_pill = |icon: crate::widgets::IslandDevIcon,
                                 primary: &str,
                                 secondary: Option<&str>,
                                 secondary_icon: Option<crate::widgets::IslandDevIcon>,
                                 secondary_positive: bool,
                                 primary_mono: bool,
                                 progress: Option<f32>,
                                 heatmap_strip: Option<&[u8; 30]>|
             -> Result<()> {
                draw_card(border_rgb)?;
                let pad = opentaskbar_ui::chip_spec::DEV_PILL_PAD;
                let right = (width_dips - pad).max(pad + 1.0);
                let fmt_sec_r =
                    self.cached_text_format(design::fonts::scaled_size(11.5), false, 2)?;
                let mark_col = if chrome == ChipChrome::Bare {
                    pal.text_secondary
                } else {
                    island_dev_brand_color(icon, &pal)
                };
                if let Some(strip) = heatmap_strip {
                    let text_w = measure_text_w(primary, &fmt_11_b_r).clamp(24.0, 56.0);
                    let show_logo = width_dips >= 150.0;
                    let strip_left = if show_logo {
                        let mark_sz = opentaskbar_ui::chip_spec::DEV_PILL_ICON;
                        let _ = design::brand_paths::draw_path_data_logo(
                            &self.d2d_factory,
                            dc,
                            island_dev_icon_path(icon),
                            mrect(pad, cy - mark_sz * 0.5, pad + mark_sz, cy + mark_sz * 0.5),
                            mark_col,
                            0.94,
                        );
                        pad + mark_sz + 7.0
                    } else {
                        pad
                    };
                    let strip_right = (right - text_w - 8.0).max(strip_left + 20.0);
                    const ROWS: usize = 3;
                    const COLS: usize = 10;
                    let layout =
                        stacked_heatmap_layout(strip_left, strip_right, height_dips, ROWS, COLS);
                    let palette = design::HeatmapPalette::GitHubGreen;
                    let mut brushes = Vec::with_capacity(5);
                    for level in 0..=4u8 {
                        let (rgb, alpha) = palette.level_rgba(level, is_dark);
                        brushes.push(dc.CreateSolidColorBrush(
                            &color_rgba(rgb.0, rgb.1, rgb.2, alpha),
                            None,
                        )?);
                    }
                    for col in 0..COLS {
                        let x = layout.origin_x + col as f32 * (layout.cell + layout.gap);
                        if x + layout.cell > strip_right + 1.0 {
                            break;
                        }
                        let (mx0, mx1) = mspan(x, x + layout.cell);
                        for row in 0..ROWS {
                            let idx = col * ROWS + row;
                            let level = usize::from(strip[idx].min(4));
                            let y = layout.origin_y + row as f32 * (layout.cell + layout.gap);
                            dc.FillRoundedRectangle(
                                &rrect(mx0, y, mx1, y + layout.cell, layout.radius),
                                &brushes[level],
                            );
                        }
                    }
                    draw_text(
                        primary,
                        &fmt_11_b_r,
                        mrect(strip_right + 4.0, 0.0, right, height_dips),
                        &p_brush,
                    );
                } else if let (Some(sec_icon), Some(sec)) =
                    (secondary_icon, secondary.filter(|s| !s.is_empty()))
                {
                    let raw_pri_w = measure_text_w(primary, &fmt_12_b_l);
                    let raw_sec_w = measure_text_w(sec, &fmt_12_b_l);
                    let layout = opentaskbar_ui::chip_spec::dev_pill_dual_layout(
                        width_dips, raw_pri_w, raw_sec_w,
                    );
                    let icon_sz = layout.pri_icon_x.1 - layout.pri_icon_x.0;
                    let text_budget = (layout.pri_text_x.1 - layout.pri_text_x.0)
                        + (layout.sec_text_x.1 - layout.sec_text_x.0);
                    let dual_fmt = if !layout.compact || raw_pri_w + raw_sec_w <= text_budget + 0.5
                    {
                        &fmt_12_b_l
                    } else if measure_text_w(primary, &fmt_11_b_l)
                        + measure_text_w(sec, &fmt_11_b_l)
                        <= text_budget + 0.5
                    {
                        &fmt_11_b_l
                    } else {
                        &fmt_10_b_l
                    };
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        island_dev_icon_path(icon),
                        mrect(
                            layout.pri_icon_x.0,
                            cy - icon_sz * 0.5,
                            layout.pri_icon_x.1,
                            cy + icon_sz * 0.5,
                        ),
                        mark_col,
                        0.95,
                    );
                    let pri_brush = if matches!(primary, "–" | "…") {
                        &s_brush
                    } else {
                        &p_brush
                    };
                    draw_text(
                        primary,
                        dual_fmt,
                        mrect(layout.pri_text_x.0, 0.0, layout.pri_text_x.1, height_dips),
                        pri_brush,
                    );
                    draw_text(
                        "·",
                        &fmt_10_c,
                        mrect(layout.sep_x.0, 0.0, layout.sep_x.1, height_dips),
                        &s_brush,
                    );
                    let sec_mark_col = if chrome == ChipChrome::Bare {
                        pal.text_secondary
                    } else {
                        island_dev_brand_color(sec_icon, &pal)
                    };
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        island_dev_icon_path(sec_icon),
                        mrect(
                            layout.sec_icon_x.0,
                            cy - icon_sz * 0.5,
                            layout.sec_icon_x.1,
                            cy + icon_sz * 0.5,
                        ),
                        sec_mark_col,
                        0.95,
                    );
                    let sec_brush = if matches!(sec, "–" | "…") {
                        &s_brush
                    } else {
                        &p_brush
                    };
                    draw_text(
                        sec,
                        dual_fmt,
                        mrect(layout.sec_text_x.0, 0.0, layout.sec_text_x.1, height_dips),
                        sec_brush,
                    );
                } else {
                    let mark_sz = opentaskbar_ui::chip_spec::DEV_PILL_ICON;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        island_dev_icon_path(icon),
                        rect(pad, cy - mark_sz * 0.5, pad + mark_sz, cy + mark_sz * 0.5),
                        mark_col,
                        0.95,
                    );
                    let tx = pad + mark_sz + opentaskbar_ui::chip_spec::DEV_PILL_ICON_GAP;
                    let text_right = (width_dips - pad).max(tx + 1.0);
                    let pri_fmt = if primary_mono {
                        self.cached_mono_text_format(design::fonts::scaled_size(11.5))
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
                        let avail_w = (text_right - tx).max(0.0);
                        let raw_pri_w = measure_text_w(primary, &pri_fmt);
                        let effective_pri_w = if primary_mono {
                            raw_pri_w.min(opentaskbar_ui::chip_spec::DEV_PILL_MONO_MAX_TEXT_W)
                        } else {
                            raw_pri_w
                        };
                        let raw_sec_w = measure_text_w(sec, sec_fmt);
                        let gap = opentaskbar_ui::chip_spec::DEV_PILL_SEC_GAP;
                        if let Some(ratio) = progress {
                            let sec_w = raw_sec_w.min(width_dips * 0.48);
                            let sec_left = (text_right - sec_w).max(tx + 24.0);
                            let pri_w = raw_pri_w.min(68.0);
                            let bar_l = tx + pri_w + opentaskbar_ui::chip_spec::DEV_PILL_BAR_GAP;
                            let bar_r = sec_left - opentaskbar_ui::chip_spec::DEV_PILL_BAR_GAP;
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
                                    rect(sec_left, 0.0, text_right, height_dips),
                                    &ok_brush,
                                );
                            } else {
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, text_right, height_dips),
                                    &s_brush,
                                );
                            }
                        } else if effective_pri_w + gap + raw_sec_w <= avail_w + 1.0 {
                            // Both primary value and delta fit without truncating the primary count.
                            let sec_left = (text_right - raw_sec_w).max(tx + effective_pri_w + gap);
                            draw_text(
                                primary,
                                &pri_fmt,
                                rect(
                                    tx,
                                    0.0,
                                    (sec_left - gap).max(tx + effective_pri_w),
                                    height_dips,
                                ),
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
                                    rect(sec_left, 0.0, text_right, height_dips),
                                    &ok_brush,
                                );
                            } else {
                                draw_text(
                                    sec,
                                    sec_fmt,
                                    rect(sec_left, 0.0, text_right, height_dips),
                                    &s_brush,
                                );
                            }
                        } else {
                            // Narrow/compact chip: keep the primary value fully legible instead of
                            // ellipsizing it into `...` just to show the secondary delta.
                            draw_text(
                                primary,
                                &pri_fmt,
                                rect(tx, 0.0, text_right, height_dips),
                                &p_brush,
                            );
                        }
                    } else {
                        draw_text(
                            primary,
                            &pri_fmt,
                            rect(tx, 0.0, text_right, height_dips),
                            &p_brush,
                        );
                    }
                }
                Ok(())
            };
            match spec {
                WidgetChipSpec::IslandProductivity(chip) => {
                    draw_card(border_rgb)?;
                    self.draw_productivity_chip(dc, chip, width_dips, height_dips, is_dark)?;
                }
                WidgetChipSpec::Styled {
                    base,
                    look,
                    data: shown,
                } => {
                    match media_hint.as_ref() {
                        Some(hint) if chrome != ChipChrome::Bare => draw_media_card(hint)?,
                        _ => draw_card(border_rgb)?,
                    }
                    if let Some(bounds) = active_sub.and_then(|zone| {
                        opentaskbar_ui::chip_look::control_bounds(shown, *look, width_dips, zone)
                    }) {
                        let ink = system_colors.map(|(ink, _)| ink);
                        super::chip_marks::paint_control_highlight(
                            dc,
                            bounds,
                            height_dips,
                            &pal,
                            ink,
                        )?;
                    }
                    let moving = match shown {
                        opentaskbar_ui::chip_look::ChipLookData::Composed(chip) => {
                            super::chip_marks::paint_composed_motion(
                                dc,
                                (base, chip),
                                data,
                                (width_dips, height_dips),
                                (is_dark, forced_colors),
                                &measure_mark_text,
                                &|marks| draw_marks(marks, None),
                            )?
                        }
                        _ => false,
                    };
                    if !moving {
                        let layout = opentaskbar_ui::chip_look::layout(
                            shown,
                            *look,
                            Some((width_dips, height_dips)),
                            &measure_mark_text,
                        );
                        draw_marks(&layout, None)?;
                    }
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
                    let crossfade = match data {
                        ChipPaintData::AwakeTransition(cf) => Some(cf),
                        _ => None,
                    };
                    let chip = crate::widgets::island_productivity::ProductivityChip::Awake {
                        countdown: if mood.is_active() {
                            remaining.clone().unwrap_or_else(|| (*label).to_owned())
                        } else {
                            (*label).to_owned()
                        },
                        mood: *mood,
                    };
                    self.draw_productivity_chip_with_awake_crossfade(
                        dc,
                        &chip,
                        crossfade,
                        width_dips,
                        height_dips,
                        is_dark,
                    )?;
                }
                WidgetChipSpec::PowerMode {
                    mode,
                    appearance,
                    color_emphasis,
                    label,
                    source_label,
                    available,
                } => {
                    use opentaskbar_core::settings::PowerModeAppearance;
                    if appearance.resolved() != PowerModeAppearance::GaugeLabel || *color_emphasis {
                        let fit = Squeeze::new(
                            width_dips,
                            height_dips,
                            self.dock_count_chip_width(spec).unwrap_or(0.0),
                        );
                        let style_args = super::power_mode_styles::PowerModeStylePaint {
                            mode: *mode,
                            appearance: *appearance,
                            color_emphasis: *color_emphasis,
                            label: label.as_ref(),
                            source_label: source_label.as_ref(),
                            available: *available,
                            width_dips: fit.width,
                            height_dips: fit.height,
                            is_dark,
                            pal: &pal,
                            border_rgb,
                            system_colors,
                        };
                        draw_card(super::power_mode_styles::power_mode_card_border(&style_args))?;
                        fit.paint(dc, || super::power_mode_styles::paint_power_mode_style(
                            self,
                            dc,
                            &p_brush,
                            &s_brush,
                            &style_args,
                        ))?;
                    } else {
                    use opentaskbar_ui::chip_spec::{
                        POWER_MODE_CHIP_GAP, POWER_MODE_CHIP_GAUGE, POWER_MODE_CHIP_PAD,
                    };
                    draw_card(border_rgb)?;
                    let (needle_ratio, progress, from_label, to_label, avail) = match data {
                        ChipPaintData::PowerModeTransition(tr) => (
                            tr.needle_ratio,
                            tr.progress.clamp(0.0, 1.0),
                            tr.from_label.as_ref(),
                            tr.to_label.as_ref(),
                            tr.available,
                        ),
                        _ => (
                            mode.gauge_ratio(),
                            1.0_f32,
                            label.as_ref(),
                            label.as_ref(),
                            *available,
                        ),
                    };
                    let accent_col = system_colors.map_or(
                        if avail { pal.accent } else { pal.text_secondary },
                        |(ink, _)| ink,
                    );
                    let track_col = system_colors.map_or(pal.text_secondary, |(ink, _)| ink);
                    let to_w = measure_text_w(to_label, &fmt_12_b_l);
                    let from_w = if progress < 0.999 && from_label != to_label {
                        measure_text_w(from_label, &fmt_12_b_l)
                    } else {
                        to_w
                    };
                    let text_w = from_w + (to_w - from_w) * progress;
                    let fit = Squeeze::new(
                        width_dips,
                        height_dips,
                        opentaskbar_ui::chip_spec::power_mode_chip_width(text_w),
                    );
                    let (width_dips, height_dips) = (fit.width, fit.height);
                    let cy = height_dips * 0.5;
                    fit.paint(dc, || {
                    let inner_w = POWER_MODE_CHIP_GAUGE + POWER_MODE_CHIP_GAP + text_w;
                    let start_x =
                        ((width_dips - inner_w) * 0.5).max(POWER_MODE_CHIP_PAD - 2.0);
                    let gauge_cx = start_x + POWER_MODE_CHIP_GAUGE * 0.5;
                    let target_rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = dc;
                    let _ = opentaskbar_ui::flyout::draw_power_gauge_d2d(
                        &self.d2d_factory,
                        target_rt,
                        gauge_cx,
                        cy,
                        7.2,
                        needle_ratio,
                        1.55,
                        color_rgba(
                            track_col.0,
                            track_col.1,
                            track_col.2,
                            if is_dark { 0.32 } else { 0.26 },
                        ),
                        color_rgba(accent_col.0, accent_col.1, accent_col.2, 0.95),
                        color_rgba(accent_col.0, accent_col.1, accent_col.2, 1.0),
                    );
                    let text_l = start_x + POWER_MODE_CHIP_GAUGE + POWER_MODE_CHIP_GAP;
                    let text_r = (width_dips - 6.0).max(text_l + 8.0);
                    if progress < 0.999 && from_label != to_label {
                        let base_fg = if avail { fg_p } else { fg_s };
                        // Two-phase fade-slide keeps outgoing and incoming labels crisp
                        // without ghosted overlap or transient mid-expansion ellipsis.
                        let out_t = (progress / 0.45).clamp(0.0, 1.0);
                        let in_t = ((progress - 0.35) / 0.65).clamp(0.0, 1.0);
                        let out_alpha = (1.0 - out_t) * base_fg.a;
                        let in_alpha = in_t * base_fg.a;
                        let clip_rc = rect(text_l, 0.0, text_r, height_dips);
                        dc.PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        if out_alpha > 0.01 {
                            let dy = -4.5 * out_t;
                            let b_out = dc.CreateSolidColorBrush(
                                &D2D1_COLOR_F {
                                    a: out_alpha,
                                    ..base_fg
                                },
                                None,
                            )?;
                            draw_text(
                                from_label,
                                &fmt_12_b_l,
                                rect(text_l, dy, text_l + from_w.max(text_r - text_l) + 4.0, height_dips + dy),
                                &b_out,
                            );
                        }
                        if in_alpha > 0.01 {
                            let dy = 4.5 * (1.0 - in_t);
                            let b_in = dc.CreateSolidColorBrush(
                                &D2D1_COLOR_F {
                                    a: in_alpha,
                                    ..base_fg
                                },
                                None,
                            )?;
                            draw_text(
                                to_label,
                                &fmt_12_b_l,
                                rect(text_l, dy, text_l + to_w.max(text_r - text_l) + 4.0, height_dips + dy),
                                &b_in,
                            );
                        }
                        dc.PopAxisAlignedClip();
                    } else {
                        draw_text(
                            to_label,
                            &fmt_12_b_l,
                            rect(text_l, 0.0, text_r, height_dips),
                            if avail { &p_brush } else { &s_brush },
                        );
                    }
                    Ok(())
                    })?;
                    }
                }
                WidgetChipSpec::Clock {
                    layout,
                    appearance,
                    time,
                    date,
                    weekday,
                    hour,
                    minute,
                    second,
                    day,
                    month_short,
                    weekday_full,
                    year,
                    tz_label,
                    numeric_date,
                    font,
                    ..
                } => {
                    use opentaskbar_core::settings::{ClockAppearance, ClockDateLayout};
                    if chrome != ChipChrome::Bare
                        && appearance.resolved() != ClockAppearance::Original
                    {
                        let second_lag_degrees = match data {
                            ChipPaintData::ClockHand { lag_degrees } => *lag_degrees,
                            _ => 0.0,
                        };
                        let style_args = super::clock_styles::ClockStylePaint {
                            appearance: *appearance,
                            time,
                            date,
                            weekday,
                            hour: *hour,
                            minute: *minute,
                            second: *second,
                            second_lag_degrees,
                            day: *day,
                            month_short,
                            weekday_full,
                            year: *year,
                            tz_label,
                            numeric_date: *numeric_date,
                            font: font.as_deref(),
                            width_dips,
                            height_dips,
                            is_dark,
                            pal: &pal,
                            system_colors,
                        };
                        super::clock_styles::paint_clock_style(
                            self,
                            dc,
                            &p_brush,
                            &s_brush,
                            &style_args,
                        )?;
                    } else {
                    let clock_family = font.as_deref();
                    let fmt_15_b_l = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_size(15.0),
                            true,
                            1,
                            clock_family,
                        )?
                    } else {
                        fmt_15_b_l.clone()
                    };
                    let fmt_14_b_c = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
                            true,
                            0,
                            clock_family,
                        )?
                    } else {
                        fmt_14_b_c.clone()
                    };
                    let fmt_14_b_l = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_role_size(design::tokens::TypeRole::ChipNumeric),
                            true,
                            1,
                            clock_family,
                        )?
                    } else {
                        fmt_14_b_l.clone()
                    };
                    let fmt_12_b_l = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_size(12.0),
                            true,
                            1,
                            clock_family,
                        )?
                    } else {
                        fmt_12_b_l.clone()
                    };
                    let fmt_10_l = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_size(10.0),
                            false,
                            1,
                            clock_family,
                        )?
                    } else {
                        fmt_10_l.clone()
                    };
                    let fmt_10_c = if clock_family.is_some() {
                        self.cached_text_format_for_family(
                            design::fonts::scaled_size(10.0),
                            false,
                            0,
                            clock_family,
                        )?
                    } else {
                        fmt_10_c.clone()
                    };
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
                        let fmt_date = self.cached_text_format_for_family(
                            design::fonts::scaled_size(12.0),
                            false,
                            1,
                            clock_family,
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
                            mrect(start + 6.0, cy - 7.5, start + 21.0, cy + 7.5),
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
                        draw_centered_text(time, time_fmt, mrect(time_l, 0.0, time_r, height_dips), &p_brush);
                        if !date_label.is_empty() && date_left < right {
                            draw_centered_text(
                                &date_label,
                                &fmt_date,
                                mrect(date_left, 0.0, (date_left + date_w + 2.0).min(right), height_dips),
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
                        let start_x = clock_inset(width_dips, 18.0 + time_w);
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
                        let inset = clock_inset(width_dips, 20.0 + text_width);
                        let (l, r, t_fmt, s_fmt) = if show_icon {
                            draw_clock_glyph(
                                mrect(inset, cy - 8.0, inset + 15.0, cy + 8.0),
                                14.0,
                                clock_icon_col,
                                0.88,
                            )?;
                            let (ml, mr) = mspan(inset + 20.0, width_dips - inset + 2.0);
                            (ml, mr, &fmt_14_b_l, &fmt_10_l)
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
                        let weekday_width = if show_wd { measure_text_w(weekday, &fmt_10_l) } else { 0.0 };
                        let date_w = measure_text_w(date, &fmt_12_b_l).max(weekday_width);
                        let time_w = measure_text_w(&steady_time, &fmt_14_b_l).max(40.0);
                        let (first_w, second_w) = if date_first { (date_w, time_w) } else { (time_w, date_w) };
                        let (first_right, div_x, second_left) = dock_clock_beside_columns(first_w);
                        let available = reserve_motif(second_left + second_w)?;
                        let inset = clock_inset(available, second_left + second_w - DOCK_CLOCK_PAD);
                        let shift = inset - DOCK_CLOCK_PAD;
                        let right = available - inset + 2.0;
                        let (first_right, div_x, second_left) = (first_right + shift, div_x + shift, second_left + shift);
                        draw_clock_glyph(
                            mrect(inset, cy - 8.0, inset + 15.0, cy + 8.0),
                            14.0,
                            clock_icon_col,
                            0.90,
                        )?;
                        let (time_l, time_r, date_l, date_r) = if date_first {
                            (second_left, right, 28.0 + shift, first_right)
                        } else {
                            (28.0 + shift, first_right, second_left, right)
                        };
                        draw_centered_text(time, &fmt_14_b_l, mrect(time_l, 0.0, time_r, height_dips), &p_brush);
                        draw_vdiv(div_x, 18.0);
                        let mid = height_dips * 0.51;
                        if show_wd {
                            draw_text(
                                date,
                                &fmt_12_b_l,
                                mrect(date_l, (mid - 14.5).max(2.0), date_r, mid + 1.0),
                                &p_brush,
                            );
                            draw_text(
                                weekday,
                                &fmt_10_l,
                                mrect(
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
                                mrect(date_l, 0.0, date_r, height_dips),
                                &p_brush,
                            );
                        }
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
                    style,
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
                        let night = sky.is_some_and(SurfaceAtmosphere::is_clear_night);
                        let glyph = char::from_u32(u32::from(
                            crate::widgets::weather_icon_glyph_at(*kind, night),
                        ))
                        .unwrap_or('\u{E753}');
                        let mut glyph_buf = [0; 4];
                        let glyph: &str = glyph.encode_utf8(&mut glyph_buf);
                        if let Some(style_data) = style.as_deref()
                            && !style_data.appearance.is_original()
                        {
                            let fit = Squeeze::new(
                                width_dips,
                                height_dips,
                                self.dock_weather_width(spec, 0.0),
                            );
                            fit.paint(dc, || super::weather::paint_weather_styled_chip(
                                dc,
                                style_data,
                                *kind,
                                glyph,
                                temp,
                                place,
                                condition,
                                fit.width,
                                fit.height,
                                dark_sky,
                                tone,
                                &p_brush,
                                &s_brush,
                                &tr_brush,
                                &fmt_15_b_l,
                                &fmt_13_b_l,
                                &fmt_11_b_l,
                                &fmt_11_l,
                                &fmt_10_b_l,
                                &fmt_10_l,
                                &fmt_10_b_c,
                                &fmt_10_c,
                                &fmt_9_l,
                                &draw_glyph,
                                &|x, h| draw_vdiv_at(x, h, fit),
                                &measure_text_w,
                                &draw_text,
                            ))?;
                        } else if !*icon_only && chrome == ChipChrome::Bare && width_dips >= 180.0 {
                            // Minimized Dynamic Island single-row layout: colored icon + bold temp
                            // + city (plus condition when it fits) on the left, Hi/Lo range right-aligned.
                            draw_glyph(
                                glyph,
                                mrect(6.0, cy - 9.0, 22.0, cy + 9.0),
                                16.0,
                                *icon_color,
                                0.98,
                            )?;
                            let range_str = today_range.as_deref().map(|range| {
                                let mut parts = range.split('/');
                                let hi = parts.next().map(str::trim).unwrap_or("");
                                let lo = parts.next().map(str::trim).unwrap_or("");
                                if !hi.is_empty() && !lo.is_empty() {
                                    format!("↑{hi} ↓{lo}")
                                } else {
                                    range.to_owned()
                                }
                            });
                            let temp_w = measure_text_w(temp, &fmt_15_b_l);
                            let place_w = measure_text_w(place, &fmt_11_l);
                            let combined = if place.is_empty() {
                                condition.clone()
                            } else if condition.is_empty() {
                                place.clone()
                            } else {
                                format!("{place} · {condition}")
                            };
                            let summary_w = if !place.is_empty() && !condition.is_empty() {
                                measure_text_w(&combined, &fmt_11_l)
                            } else {
                                0.0
                            };
                            let range_w = range_str
                                .as_deref()
                                .map(|s| measure_text_w(s, &fmt_11_b_r))
                                .unwrap_or(0.0);
                            let pl = weather_compact_pill_layout(
                                width_dips, temp_w, place_w, summary_w, range_w,
                            );
                            draw_text(
                                temp,
                                &fmt_15_b_l,
                                mrect(pl.temp_l, 0.0, pl.temp_r, height_dips),
                                &p_brush,
                            );
                            let info_text = if place.is_empty() {
                                condition.as_str()
                            } else if pl.show_condition {
                                combined.as_str()
                            } else {
                                place.as_str()
                            };
                            draw_text(
                                info_text,
                                &fmt_11_l,
                                mrect(pl.info_l, 0.0, pl.info_r, height_dips),
                                &s_brush,
                            );
                            if let Some(ref rtxt) = range_str {
                                draw_text(
                                    rtxt,
                                    &fmt_11_b_r,
                                    mrect(pl.range_l, 0.0, pl.range_r, height_dips),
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
                        let well_rect = mrect(well_l, well_t, well_l + well_sz, well_t + well_sz);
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
                            mrect(temp_l, 0.0, temp_r, height_dips),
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
                                mrect(px, (mid - 13.5).max(2.0), pr, mid + 1.0),
                                &p_brush,
                            );
                            draw_text(
                                condition,
                                &fmt_10_l,
                                mrect(px, mid - 0.5, pr, (mid + 13.0).min(height_dips - 2.0)),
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
                                    mrect(sep_x + 6.0, (mid - 13.0).max(2.0), width_dips - 6.0, mid + 0.5),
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
                    mode,
                    unit,
                } => {
                    draw_card(border_rgb)?;
                    self.draw_period_progress_chip(
                        dc,
                        unit.split_once(" · ").map_or(unit.as_str(), |(period, _)| period),
                        percent,
                        *ratio,
                        *mode,
                        width_dips,
                        height_dips,
                        is_dark,
                    )?;
                }
                WidgetChipSpec::Timed {
                    is_focus,
                    running: _,
                    text,
                } => {
                    draw_card(border_rgb)?;
                    if *is_focus && chrome != ChipChrome::Bare {
                        // Subtle left-to-right accent wash (`wash-focus` from `dock-chips-v4.html`).
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: color_rgba(pal.accent.0,pal.accent.1,pal.accent.2, if is_dark { 0.16 } else { 0.12 }),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.70,
                                color: color_rgba(pal.accent.0,pal.accent.1,pal.accent.2, 0.0),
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
                WidgetChipSpec::SystemStats {
                    columns,
                    appearance,
                    alert_colors,
                    temp_text,
                    temp_alert,
                    histories,
                } => {
                    draw_card(border_rgb)?;
                    if !appearance.is_original() {
                        let natural = crate::widgets::stats_width_dips_for_appearance(
                            *appearance,
                            columns.len().clamp(1, 3) as u8,
                            temp_text.is_some(),
                        );
                        let fit = Squeeze::new(width_dips, height_dips, natural);
                        fit.paint(dc, || super::resources::paint_system_stats_style(
                            self,
                            dc,
                            *appearance,
                            columns,
                            *alert_colors,
                            temp_text.as_deref(),
                            *temp_alert,
                            histories,
                            fit.width,
                            fit.height,
                            card_style.radius(height_dips) / fit.scale,
                            is_dark,
                            tone,
                            &pal,
                            &p_brush,
                            &s_brush,
                            &tr_brush,
                            &fmt_11_b_l,
                            &fmt_11_b_c,
                            &fmt_10_l,
                            &draw_glyph,
                            &measure_text_w,
                            &draw_text,
                        ))?;
                    } else if columns.is_empty() {
                        draw_text("–", &fmt_11_b_c, rect(8.0, 0.0, width_dips - 8.0, height_dips), &s_brush);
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
                                col.label,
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
                    appearance,
                    show_icon,
                    down_ratio,
                    up_ratio,
                    down_dominant,
                } => {
                    draw_card(border_rgb)?;
                    if appearance.resolved().is_original() {
                        let down_col = pal.accent;
                        let up_col = pal.success;
                        let rx = if !*compact && up_history.len().max(down_history.len())>=3 {
                            let sx = 8.0_f32;
                            let sw = (width_dips * 0.30).clamp(32.0, 44.0);
                            let lane_gap = 2.5_f32;
                            let top_pad = 5.0_f32;
                            let lh = ((height_dips - top_pad * 2.0 - lane_gap) * 0.5).max(8.0);
                            let draw_lane = |samples: &[f32],
                                             ly: f32,
                                             col: (u8, u8, u8)|
                             -> Result<()> {
                                if samples.len() < 3 { return Ok(()); }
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

                                let pts: Vec<Vector2> = {
                                    let n = samples.len();
                                    samples
                                        .iter()
                                        .enumerate()
                                        .map(|(i, &v)| Vector2 {
                                            X: sx + 1.5 + (i as f32 / (n - 1) as f32) * (sw - 3.0),
                                            Y: (ly + lh - 1.5) - v.clamp(0.0, 1.0) * (lh - 3.5),
                                        })
                                        .collect()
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
                        let (unit_x, num_fmt) = if *compact && down_history.len().max(up_history.len())>=3 {
                            let unit_w = measure_text_w("Mbit/s", &fmt_10_l)
                                .max(design::fonts::scaled_size(30.0));
                            let num_w = compact_netspeed_number_width(width_dips, unit_w);
                            (num_x + num_w + 2.0, &fmt_11_b_r)
                        } else {
                            let unit_w = [down.as_str(), up.as_str()]
                                .iter()
                                .map(|t| {
                                    t.rsplit_once(' ')
                                        .map_or(0.0, |(_, unit)| measure_text_w(unit, &fmt_10_l))
                                })
                                .fold(0.0_f32, f32::max);
                            ((width_dips - 7.0 - unit_w).max(rx + 36.0), &fmt_11_b_l)
                        };
                        for (glyph, col, text, y_top, y_bot, num_top, num_bot) in [
                            (
                                "\u{E74A}",
                                up_col,
                                up.as_str(),
                                (mid - 14.0).max(2.0),
                                mid,
                                (mid - 15.0).max(2.0),
                                mid + 1.0,
                            ),
                            (
                                "\u{E74B}",
                                down_col,
                                down.as_str(),
                                mid,
                                (mid + 14.0).min(height_dips - 2.0),
                                mid - 1.0,
                                (mid + 15.0).min(height_dips - 2.0),
                            ),
                        ] {
                            let (num, unit) = text.rsplit_once(' ').unwrap_or((text, ""));
                            draw_glyph(glyph, rect(rx, y_top, rx + 11.0, y_bot), 9.5, col, 0.98)?;
                            draw_text(
                                num,
                                num_fmt,
                                rect(num_x, num_top, unit_x - 2.0, num_bot),
                                &p_brush,
                            );
                            draw_text(
                                unit,
                                &fmt_10_l,
                                rect(unit_x, y_top, width_dips - 5.0, num_bot.min(y_bot + 1.0)),
                                &s_brush,
                            );
                        }
                    } else {
                        let natural = crate::widgets::netspeed_width_dips_for(
                            *appearance,
                            *compact,
                            *show_icon,
                        );
                        let fit = Squeeze::new(width_dips, height_dips, natural);
                        fit.paint(dc, || super::net_speed::paint_net_speed_chip(
                            dc,
                            *appearance,
                            down,
                            up,
                            *down_ratio,
                            *up_ratio,
                            *down_dominant,
                            *show_icon,
                            *compact,
                            fit.width,
                            fit.height,
                            is_dark,
                            tone,
                            &pal,
                            &p_brush,
                            &s_brush,
                            &tr_brush,
                            &fmt_11_b_l,
                            &fmt_11_b_r,
                            &fmt_10_b_l,
                            &fmt_10_l,
                            &fmt_9_l,
                            &draw_glyph,
                            &|x, h| draw_vdiv_at(x, h, fit),
                            &measure_text_w,
                            &draw_text,
                        ))?;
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
                        let dir = opentaskbar_ui::direction::direction();
                        let sx = ((width_dips - 36.0) * 0.5).max(8.0);
                        let (gl, gr) = opentaskbar_ui::direction::mirror_span(
                            dir,
                            0.0,
                            width_dips,
                            sx,
                            sx + 15.0,
                        );
                        let (tl, tr) = opentaskbar_ui::direction::mirror_span(
                            dir,
                            0.0,
                            width_dips,
                            sx + 18.0,
                            width_dips - 6.0,
                        );
                        draw_glyph("\u{E83E}", rect(gl, cy - 8.0, gr, cy + 8.0), 14.0, pal.text_secondary, 0.90)?;
                        draw_text(loc::t(loc::Key::BatteryAc), &fmt_12_b_l, rect(tl, 0.0, tr, height_dips), &s_brush);
                    } else {
                        let effective_border = if border_rgb.is_none() && *percent <= 25 {
                            Some(pal.danger)
                        } else {
                            border_rgb
                        };
                        draw_card(effective_border)?;

                        let (bx, by, side_pad) = if chrome == ChipChrome::FrostedPill {
                            (8.0_f32, 6.0_f32, 12.5_f32)
                        } else {
                            (4.0_f32, 4.0_f32, 8.5_f32)
                        };
                        let bw = (width_dips - bx - side_pad).max(12.0);
                        let bh = (height_dips - by * 2.0).max(12.0);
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

                        // Restore v0.3.8-stable Aurora-aligned gradient palette:
                        // (left_col, right_col, glow_col, back_wave_col).
                        let (left_c, right_c, glow_c, back_c) = if *percent <= 25 {
                            (
                                (0xc2_u8, 0x30_u8, 0x42_u8),
                                (0xec, 0x5e, 0x6c),
                                (0xf8, 0x71, 0x71),
                                (0xf4, 0x80, 0x8a),
                            )
                        } else if *percent <= 50 {
                            (
                                (0xc0_u8, 0x7e_u8, 0x22_u8),
                                (0xf2, 0xb8, 0x4e),
                                (0xfb, 0xbf, 0x24),
                                (0xf5, 0xc8, 0x70),
                            )
                        } else {
                            (
                                (0x1d_u8, 0x94_u8, 0x86_u8),
                                (0x44, 0xd6, 0xb8),
                                (0x2d, 0xd4, 0xbf),
                                (0x60, 0xe2, 0xc8),
                            )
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

                            // Reuse one white solid brush across particles and the
                            // meniscus highlight instead of creating a brush per draw.
                            let white_b = dc.CreateSolidColorBrush(&color_rgba(0xff, 0xff, 0xff, 1.0), None)?;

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
                                            white_b.SetOpacity(alpha);
                                            dc.FillEllipse(
                                                &D2D1_ELLIPSE { point: Vector2 { X: px, Y: py }, radiusX: 1.35, radiusY: 1.35 },
                                                &white_b,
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
                                white_b.SetOpacity(0.44);
                                if *charging {
                                    let edge_geom: windows::Win32::Graphics::Direct2D::ID2D1Geometry =
                                        build_wave(edge_x, amp, *wave_phase, false)?.into();
                                    dc.DrawGeometry(&edge_geom, &white_b, 1.1, Some(&stroke));
                                } else {
                                    dc.DrawLine(
                                        Vector2 { X: edge_x - 0.5, Y: by },
                                        Vector2 { X: edge_x - 0.5, Y: by + bh },
                                        &white_b,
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

                        // Restore v0.3.8-stable subtle light-only translucent pill over
                        // the meniscus instead of stamping an opaque surface box on both themes.
                        let mid_light_meniscus = !is_dark && (35..=70).contains(percent);
                        let use_dark_ink = if !is_dark && *percent < 35 {
                            true
                        } else if mid_light_meniscus {
                            false
                        } else {
                            let fill_fg = design::tokens::Rgba::from_rgb(
                                right_c.0, right_c.1, right_c.2,
                            )
                            .best_foreground(None, 4.5);
                            fill_fg.luminance() < 0.25 && is_dark
                        };
                        let fg_rgb = if use_dark_ink {
                            pal.text_primary
                        } else {
                            (0xff, 0xff, 0xff)
                        };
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
                WidgetChipSpec::Bluetooth {
                    appearance,
                    tier,
                    devices,
                } => {
                    draw_card(border_rgb)?;
                    let motion = match data {
                        ChipPaintData::WirelessMotion(m) => Some(m),
                        _ => None,
                    };
                    use opentaskbar_core::settings::WirelessBatteryAppearance;
                    let natural = if appearance.resolved() == WirelessBatteryAppearance::Classic {
                        0.0
                    } else {
                        opentaskbar_ui::chip_spec::bluetooth_chip_width_dips(
                            *appearance,
                            *tier,
                            devices,
                        )
                    };
                    let fit = Squeeze::new(width_dips, height_dips, natural);
                    fit.paint(dc, || super::wireless_battery::paint_wireless_battery_chip(
                        self,
                        dc,
                        *appearance,
                        *tier,
                        devices,
                        fit.width,
                        fit.height,
                        is_dark,
                        &pal,
                        motion,
                        &tr_brush,
                        &s_brush,
                        &fmt_11_b_l,
                        &fmt_10_b_l,
                        &fmt_10_b_c,
                        &fmt_10_l,
                        &fmt_9_l,
                        &draw_glyph,
                        &|x, h| draw_vdiv_at(x, h, fit),
                        &measure_text_w,
                        &draw_text,
                    ))?;
                }
                WidgetChipSpec::Storage {
                    drives,
                    appearance,
                    entries,
                    all_entries,
                    alert_colors,
                    show_all_drives,
                } => {
                    draw_card(border_rgb)?;
                    if !appearance.is_original() {
                        let shown = entries.len().max(1);
                        let natural = crate::widgets::storage_width_dips_for_appearance(
                            *appearance,
                            shown,
                            all_entries.len().max(shown),
                            false,
                            false,
                        );
                        let fit = Squeeze::new(width_dips, height_dips, natural);
                        fit.paint(dc, || super::resources::paint_storage_style(
                            self,
                            dc,
                            *appearance,
                            entries,
                            all_entries,
                            *alert_colors,
                            *show_all_drives,
                            fit.width,
                            fit.height,
                            card_style.radius(height_dips) / fit.scale,
                            is_dark,
                            tone,
                            &pal,
                            &p_brush,
                            &s_brush,
                            &tr_brush,
                            &fmt_11_b_l,
                            &fmt_11_b_c,
                            &fmt_10_l,
                            &draw_glyph,
                            &measure_text_w,
                            &draw_text,
                        ))?;
                    } else if drives.is_empty() {
                        draw_glyph("\u{EDA2}",rect(10.0,cy-8.0,26.0,cy+8.0),15.0,pal.text_secondary,1.0)?;
                        draw_text("–", &fmt_11_b_c, rect(30.0, 0.0, width_dips - 8.0, height_dips), &s_brush);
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
                            let bar_col = used_ratio.map_or(pal.accent, |ratio| {
                                crate::widgets::storage_used_tone(&pal, ratio)
                            });
                            let percent_label = used_ratio.map_or_else(
                                || "–".to_owned(),
                                |r| crate::widgets::format_percent((r * 100.0).round() as u32),
                            );
                    let letter_w = (measure_text_w(letter, &fmt_11_b_l) + 2.0).min(seg_w);
                    let percent_w = measure_text_w(&percent_label, &fmt_11_b_r) + 2.0;
                    let percent_l = (sx + seg_w - percent_w)
                        .max(sx + letter_w + 2.0)
                        .min(sx + seg_w);
                    let ms = |l: f32, r: f32| {
                        opentaskbar_ui::direction::mirror_span(dir, sx, sx + seg_w, l, r)
                    };
                    let (ll, lr) = ms(sx, sx + letter_w);
                    let (pl, pr) = ms(percent_l, sx + seg_w);
                    draw_text(letter, &fmt_11_b_l, rect(ll, 3.0, lr, 16.0), &p_brush);
                    draw_text(&percent_label, &fmt_11_b_r, rect(pl, 3.0, pr, 16.0), &s_brush);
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
                    let hint = media_hint
                        .clone()
                        .unwrap_or_else(crate::widgets::chip_media_hint);
                    let is_bare = chrome == ChipChrome::Bare;
                    if !is_bare {
                        draw_media_card(&hint)?;
                    }
                    if !is_bare
                        && hint.style != opentaskbar_core::settings::MediaChipStyle::Original
                    {
                        self.paint_media_custom_style(
                            dc,
                            &super::media_styles::MediaStylePaintParams {
                                title,
                                artist,
                                position_text,
                                duration_text,
                                progress: *progress,
                                hint: &hint,
                                width_dips,
                                height_dips,
                                card_radius: card_style.radius(height_dips),
                                is_dark,
                                active_sub,
                                pal: &pal,
                                tone,
                                fmt_11_b_l: &fmt_11_b_l,
                                fmt_10_l: &fmt_10_l,
                                fmt_9_l: &fmt_9_l,
                                tnum_typo: &tnum_typo,
                                p_brush: &p_brush,
                                s_brush: &s_brush,
                            },
                        )?;
                        return Ok(());
                    }
                    let has_timeline_row = !is_bare
                        && hint.has_media
                        && (hint.timeline_status.is_ready() || hint.timeline_status.is_live());
                    let bottom_reserve = if has_timeline_row { 14.0_f32 } else { 0.0_f32 };
                    let top_band_h = (height_dips - bottom_reserve).max(16.0);
                    // One geometry source for the album art and transport
                    // buttons, shared with their hit-testing.
                    let controls =
                        crate::widgets::media_chip_controls(width_dips, top_band_h, is_bare);
                    let art_sz = controls.art.1 - controls.art.0;
                    let art_y = if has_timeline_row {
                        ((top_band_h - art_sz) * 0.5).max(3.0)
                    } else {
                        cy - art_sz * 0.5
                    };
                    let art_rect = rect(
                        controls.art.0,
                        art_y,
                        controls.art.1,
                        art_y + art_sz,
                    );
                    let art_rr = D2D1_ROUNDED_RECT { rect: art_rect, radiusX: 7.0, radiusY: 7.0 };
                    let decoded_cover = hint.cover_pixels.clone().or_else(|| {
                        hint.cover_path.as_ref().and_then(|path| {
                            crate::widgets::widget_icons::load_bgra(std::path::Path::new(path))
                        })
                    });
                    let mut drew_cover = false;
                    if let Some(decoded) = decoded_cover {
                        // Same cover repainted (media tick / wave): reuse the
                        // uploaded texture instead of re-uploading the pixels.
                        if let Some(bitmap) = self
                            .widget_icon_bitmaps
                            .borrow_mut()
                            .bitmap(dc, &decoded)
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
                            dc.DrawBitmap(&bitmap, Some(&art_rect), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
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


                    let info_l = controls.art.1 + 8.0;
                    let bh = 26.0_f32.min(height_dips - 8.0).max(20.0);
                    let by = cy - bh * 0.5;
                    let accent_rgb = pal.widget_accent;
                    // Media artwork, live dot, transport buttons, and seek timeline stay
                    // physically LTR per Fluent/Material RTL rules. Override layout reading
                    // direction and alignment so text never jumps to the opposite edge in RTL.
                    let draw_media_text =
                        |text: &str,
                         fmt: &IDWriteTextFormat,
                         r: D2D_RECT_F,
                         brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
                         align_right: bool| {
                            if text.is_empty() {
                                return;
                            }
                            let wtxt: Vec<u16> = text.encode_utf16().collect();
                            let max_w = (r.right - r.left).max(1.0);
                            let max_h = (r.bottom - r.top).max(1.0);
                            if let Ok(layout) = self
                                .dwrite_factory
                                .CreateTextLayout(&wtxt, fmt, max_w, max_h)
                            {
                                let _ = layout.SetReadingDirection(
                                    windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
                                );
                                let _ = layout.SetTextAlignment(if align_right {
                                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING
                                } else {
                                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING
                                });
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
                                dc.DrawTextLayout(
                                    Vector2 { X: r.left, Y: r.top },
                                    &layout,
                                    brush,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                );
                            }
                        };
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
                        draw_media_text(
                            title,
                            idle_fmt,
                            rect(info_l, 0.0, play_x - 6.0, height_dips),
                            &s_brush,
                            false,
                        );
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
                        let controls_l = controls.buttons[0].0;
                        let text_r = controls_l - 6.0;
                        let mid = top_band_h * 0.50;
                        let show_artist = top_band_h >= 26.0 && !artist.is_empty();
                        let title_bottom = if show_artist { mid + 2.0 } else { top_band_h };
                        let title_top = if show_artist { 1.0 } else { 0.0 };
                        draw_media_text(
                            title,
                            &fmt_11_b_l,
                            rect(info_l, title_top, text_r, title_bottom),
                            &p_brush,
                            false,
                        );
                        if show_artist {
                            draw_media_text(
                                artist,
                                &fmt_10_l,
                                rect(info_l, mid + 1.0, text_r, top_band_h),
                                &s_brush,
                                false,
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
                            draw_media_text(
                                position_text,
                                &fmt_9_l,
                                rect(row.elapsed_left, row.text_top, row.elapsed_right, row.text_bottom),
                                &s_brush,
                                false,
                            );
                            draw_media_text(
                                duration_text,
                                &fmt_9_l,
                                rect(row.duration_left, row.text_top, row.duration_right, row.text_bottom),
                                &s_brush,
                                true,
                            );
                            if row.bar_width > 4.0 {
                                // Media timeline stays left-to-right per Fluent/Material RTL rules.
                                draw_bar_ltr(
                                    dc,
                                    row.bar_left,
                                    row.bar_top,
                                    row.bar_width,
                                    row.bar_height,
                                    row.bar_height * 0.5,
                                    *progress,
                                    1.5,
                                    &tr_brush,
                                    hint.progress_accent.map_or(accent_rgb, |accent| tone.rgb(accent)),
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
                            draw_media_text(
                                position_text,
                                &fmt_9_l,
                                rect(17.0, time_top, width_dips - 8.0, time_bottom),
                                &s_brush,
                                false,
                            );
                        }

                        // 3 sub-buttons: 0=Prev, 1=Play/Pause (dynamic glyph), 2=Next
                        let play_glyph = if hint.playing { "\u{E769}" } else { "\u{E768}" };
                        if is_bare {
                            let [prev, play, next] = controls.buttons;
                            let btns = [
                                (prev.0, prev.1 - prev.0, "\u{E892}", false),
                                (play.0, play.1 - play.0, play_glyph, true),
                                (next.0, next.1 - next.0, "\u{E893}", false),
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
                            let [prev, play, next] = controls.buttons;
                            let btns: [(f32, f32, &str, bool); 3] = [
                                (prev.0, prev.1 - prev.0, "\u{E892}", false),
                                (play.0, play.1 - play.0, play_glyph, true),
                                (next.0, next.1 - next.0, "\u{E893}", false),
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
                WidgetChipSpec::ScreenTime {
                    style,
                    total,
                    secondary,
                    goal_ratio_permille,
                    paused,
                    top_apps,
                    ..
                } => {
                    draw_card(border_rgb)?;
                    let natural = self.dock_count_chip_width(spec).unwrap_or(0.0);
                    let fit = Squeeze::new(width_dips, height_dips, natural);
                    fit.paint(dc, || self.paint_screen_time_chip(
                        dc,
                        *style,
                        total,
                        secondary,
                        *goal_ratio_permille,
                        *paused,
                        top_apps,
                        fit.width,
                        fit.height,
                        is_dark,
                        &pal,
                        chrome,
                        &p_brush,
                        &s_brush,
                        system_colors,
                    ))?;
                }
                WidgetChipSpec::Audio { volume, muted } => {
                    draw_card(border_rgb)?;
                    let silent = *muted || *volume == 0;
                    let glyph = if silent { "\u{E74F}" } else if *volume < 50 { "\u{E993}" } else { "\u{E995}" };
                    let icon_col = if *muted { pal.danger } else if *volume == 0 { pal.text_secondary } else { pal.text_primary };
                    let txt = crate::widgets::format_percent(*volume);
                    let natural_w =
                        opentaskbar_ui::chip_spec::audio_chip_width(measure_text_w(&txt, &fmt_12_b_l));
                    let compact = width_dips < natural_w - 0.5;
                    let pad = if compact { 7.0 } else { opentaskbar_ui::chip_spec::AUDIO_CHIP_PAD };
                    let icon_w = opentaskbar_ui::chip_spec::AUDIO_CHIP_ICON;
                    let text_l = pad + icon_w + opentaskbar_ui::chip_spec::AUDIO_CHIP_ICON_GAP;
                    let text_r = (width_dips - pad).max(text_l + 1.0);
                    draw_glyph(glyph, rect(pad, cy - 9.0, pad + icon_w, cy + 7.0), 15.0, icon_col, 0.96)?;
                    draw_text(
                        &txt,
                        if compact { &fmt_11_b_l } else { &fmt_12_b_l },
                        rect(text_l, 0.0, text_r, height_dips - 3.0),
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
                    let warm_sun=pal.warning;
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
                            || "–".to_owned(),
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
                        let labels = [*region_label, *window_label, *fullscreen_label];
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
                WidgetChipSpec::QuickSettings { pills, order } => {
                    draw_card(border_rgb)?;
                    // One segmented surface groups both split radio controls with the
                    // Night light and flyout buttons, matching the Quick Toggles card.
                    let layout = crate::dock::layout::quick_settings_layout(width_dips, order);
                    let scale = layout.scale;
                    let zones = layout.zones;
                    let active_ink = design::tokens::Rgba::from_rgb(
                        pal.accent.0,
                        pal.accent.1,
                        pal.accent.2,
                    )
                    .best_foreground(design::active_accent_text(), 4.5);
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
                            color_rgba(pal.accent.0, pal.accent.1, pal.accent.2, if icon_hover || chev_hover {0.85} else {1.0});

                        let split_rect = D2D1_ROUNDED_RECT {
                            rect: rect(x0, cy - side, x1, cy + side),
                            radiusX: side,
                            radiusY: side,
                        };
                        if active {
                            dc.FillRoundedRectangle(&split_rect, &dc.CreateSolidColorBrush(&accent,None)?);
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
                        let sep = if active {
                            color_rgba(active_ink.0, active_ink.1, active_ink.2, 0.24)
                        } else {
                            color_rgba(
                                pal.text_primary.0,
                                pal.text_primary.1,
                                pal.text_primary.2,
                                if is_dark { 0.12 } else { 0.08 },
                            )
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
                        let icon = if active {active_ink} else if icon_hover {pal.text_primary} else {pal.text_secondary};
                        let icon_color = color_rgba(icon.0,icon.1,icon.2,1.0);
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
                        let chev_color=if active {active_ink} else if chev_hover {pal.text_primary} else {pal.text_secondary};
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
                        let fill=color_rgba(pal.accent.0,pal.accent.1,pal.accent.2,if hov {0.85} else {1.0});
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
                    let moon = if active {active_ink} else if hov {pal.text_primary} else {pal.text_secondary};
                    let moon_color=color_rgba(moon.0,moon.1,moon.2,1.0);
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
                        draw_glyph("\u{E708}",rect(10.0,cy-8.0,26.0,cy+8.0),15.0,pal.text_secondary,1.0)?;
                        draw_text(status.as_deref().unwrap_or_default(),&fmt_11_l,rect(32.0,0.0,width_dips-6.0,height_dips),&s_brush);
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
                        status.as_deref().unwrap_or("–"),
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
                    let pad = opentaskbar_ui::chip_spec::STREAM_COUNT_PAD;
                    let icon_sz = opentaskbar_ui::chip_spec::STREAM_COUNT_ICON;
                    let text_l = pad + icon_sz + opentaskbar_ui::chip_spec::STREAM_COUNT_ICON_GAP;
                    let avail_w = (width_dips - text_l - pad).max(1.0);
                    let label_fmt = if measure_text_w(label, &fmt_15_b_l) <= avail_w + 0.5 {
                        &fmt_15_b_l
                    } else if measure_text_w(label, &fmt_13_b_l) <= avail_w + 0.5 {
                        &fmt_13_b_l
                    } else {
                        &fmt_11_b_l
                    };
                    let count_w = measure_text_w(label, label_fmt);
                    let width_dips = reserve_motif(text_l + count_w)?;
                    draw_brand(
                        "twitch",
                        rect(pad, cy - icon_sz * 0.5, pad + icon_sz, cy + icon_sz * 0.5),
                        icon_col,
                    )?;
                    draw_text(
                        label,
                        label_fmt,
                        rect(text_l, 0.0, (width_dips - pad).max(text_l + 1.0), height_dips),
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
                    let pad = opentaskbar_ui::chip_spec::STREAM_COUNT_PAD;
                    let icon_sz = opentaskbar_ui::chip_spec::STREAM_COUNT_ICON;
                    let text_l = pad + icon_sz + opentaskbar_ui::chip_spec::STREAM_COUNT_ICON_GAP;
                    let avail_w = (width_dips - text_l - pad).max(1.0);
                    let count_fmt = if measure_text_w(&count_text, &fmt_15_b_l) <= avail_w + 0.5 {
                        &fmt_15_b_l
                    } else if measure_text_w(&count_text, &fmt_13_b_l) <= avail_w + 0.5 {
                        &fmt_13_b_l
                    } else {
                        &fmt_11_b_l
                    };
                    let count_w = measure_text_w(&count_text, count_fmt);
                    let width_dips = reserve_motif(text_l + count_w)?;
                    draw_brand(
                        "kick",
                        rect(pad, cy - icon_sz * 0.5, pad + icon_sz, cy + icon_sz * 0.5),
                        icon_col,
                    )?;
                    draw_text(
                        &count_text,
                        count_fmt,
                        rect(text_l, 0.0, (width_dips - pad).max(text_l + 1.0), height_dips),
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
                        let chip_bg = color_rgba(
                            pal.text_primary.0,
                            pal.text_primary.1,
                            pal.text_primary.2,
                            if is_dark { 0.10 } else { 0.07 },
                        );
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
                    ..
                } => {
                    draw_card(border_rgb)?;
                    let icon_x = 18.0_f32;
                    if *signed_out {
                        draw_email_provider_mark(dc,icon_x,cy,16.0,crate::widgets::telemetry::EmailProvider::Generic,pal.text_secondary)?;
                        draw_text(sign_in_label,&fmt_12_b_l,rect(32.0,0.0,width_dips-8.0,height_dips),&s_brush);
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
                            let fg = design::tokens::Rgba::from_rgb(
                                pal.accent.0,
                                pal.accent.1,
                                pal.accent.2,
                            )
                            .best_foreground(design::active_accent_text(), 4.5);
                        (
                                color_rgba(
                                    pal.accent.0,
                                    pal.accent.1,
                                    pal.accent.2,
                                    0.98,
                                ),
                                dc.CreateSolidColorBrush(
                                    &color_rgba(fg.r, fg.g, fg.b, 1.0),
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
                        &WidgetIcon::Glyph(if *has_remaining { 0xE739 } else { 0xE73A }),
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
                        let chip_bg = color_rgba(
                            pal.text_primary.0,
                            pal.text_primary.1,
                            pal.text_primary.2,
                            if is_dark { 0.10 } else { 0.07 },
                        );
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
                    let mut meta_l = count_r + 6.0;
                    let right = width_dips - 8.0;
                    if meta_l + measure_text_w(types_summary, &fmt_10_l) > right {
                        // Give the types the slack behind the count before cutting them.
                        let count = measure_text_w(count_label, &fmt_11_b_l).ceil();
                        meta_l = meta_l.min(count_l + count + 8.0);
                    }
                    // The first type stays whole, with an ellipsis for the others.
                    let first = types_summary.split_whitespace().next().unwrap_or_default();
                    let least = measure_text_w(&format!("{first} …"), &fmt_10_l)
                        .min(measure_text_w(types_summary, &fmt_10_l));
                    if !types_summary.is_empty() && meta_l + least <= right {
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
                | WidgetChipSpec::AiStyled { .. }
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
                        None,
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
                    // Shrinks the counts before cutting them, and keeps the main one alone
                    // whole when both stay too long.
                    let fitted = |size: f32, room: f32| {
                        let format = |size| {
                            self.cached_text_format(design::fonts::scaled_size(size), true, 1)
                        };
                        let shrunk = |text: &str| -> Result<(IDWriteTextFormat, bool)> {
                            let whole = format(size)?;
                            let needed = measure_text_w(text, &whole);
                            if needed <= room {
                                return Ok((whole, true));
                            }
                            let size = (size * 2.0 * (room / needed)).floor().max(18.0) * 0.5;
                            let small = format(size)?;
                            let fits = measure_text_w(text, &small) <= room + 0.5;
                            Ok((small, fits))
                        };
                        Result::<(&str, IDWriteTextFormat)>::Ok(match shrunk(&value_display)? {
                            (format, true) => (value_display.as_str(), format),
                            _ => (primary_count.as_str(), shrunk(primary_count)?.0),
                        })
                    };
                    if width_dips >= 96.0 && height_dips >= 30.0 && !handle.is_empty() {
                        draw_vdiv(32.0, 18.0);
                        let tx = 39.0;
                        let mid = height_dips * 0.49;
                        let (value, value_format) = fitted(12.0, width_dips - 8.0 - tx)?;
                        draw_text(
                            handle,
                            &fmt_10_l,
                            rect(tx, (mid - 13.0).max(2.0), width_dips - 8.0, mid),
                            &s_brush,
                        );
                        draw_text(
                            value,
                            &value_format,
                            rect(
                                tx,
                                mid - 0.5,
                                width_dips - 8.0,
                                (mid + 14.0).min(height_dips - 3.0),
                            ),
                            &p_brush,
                        );
                    } else {
                        let tx=if spec.show_follower_icon() {
                            draw_glyph("\u{E77B}",rect(31.0,cy-7.0,45.0,cy+7.0),12.0,pal.text_secondary,1.0)?;
                            49.0
                        }else{31.0};
                        let (value, value_format) = fitted(13.0, width_dips - 8.0 - tx)?;
                        draw_text(
                            value,
                            &value_format,
                            rect(tx, 0.0, width_dips - 8.0, height_dips),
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
                    issues_muted,
                } => {
                    draw_card(border_rgb)?;
                    let pr_w = measure_text_w(prs, &fmt_12_b_l);
                    let issue_w = measure_text_w(issues, &fmt_12_b_l);
                    let layout =
                        opentaskbar_ui::chip_spec::pr_issues_chip_layout(width_dips, pr_w, issue_w);
                    if let Some((lx0, lx1)) = layout.logo_x {
                        let logo_sz = lx1 - lx0;
                        let _ = design::brand_paths::draw_brand_logo(
                            &self.d2d_factory,
                            dc,
                            "dev_github_notifications",
                            rect(lx0, cy - logo_sz * 0.5, lx1, cy + logo_sz * 0.5),
                            pal.text_primary,
                            if *available { 0.96 } else { 0.65 },
                        );
                    }
                    let pr_col = if *available {
                        pal.success
                    } else {
                        pal.text_secondary
                    };
                    let issue_active = *available && !*issues_muted;
                    let issue_col = if issue_active {
                        pal.accent
                    } else {
                        pal.text_secondary
                    };
                    let pr_brush = if *available { &p_brush } else { &s_brush };
                    let issue_brush = if issue_active { &p_brush } else { &s_brush };
                    let pick_count_fmt = |text: &str, avail_w: f32| {
                        if measure_text_w(text, &fmt_12_b_l) <= avail_w + 0.5 {
                            &fmt_12_b_l
                        } else if measure_text_w(text, &fmt_11_b_l) <= avail_w + 0.5 {
                            &fmt_11_b_l
                        } else {
                            &fmt_10_b_l
                        }
                    };
                    let icon_sz = layout.pr_icon_x.1 - layout.pr_icon_x.0;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_PR_PATH,
                        rect(
                            layout.pr_icon_x.0,
                            cy - icon_sz * 0.5,
                            layout.pr_icon_x.1,
                            cy + icon_sz * 0.5,
                        ),
                        pr_col,
                        0.98,
                    );
                    let pr_fmt =
                        pick_count_fmt(prs, (layout.pr_text_x.1 - layout.pr_text_x.0).max(1.0));
                    draw_text(
                        prs,
                        pr_fmt,
                        rect(layout.pr_text_x.0, 0.0, layout.pr_text_x.1, height_dips),
                        pr_brush,
                    );
                    let divider = pr_issues_divider_color(div_c, chip_system_colors().is_some());
                    let divider = dc.CreateSolidColorBrush(&divider, None)?;
                    draw_vdiv_with(layout.div_x, (height_dips - 16.0).max(12.0), &divider);
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_ISSUE_PATH,
                        rect(
                            layout.issue_icon_x.0,
                            cy - icon_sz * 0.5,
                            layout.issue_icon_x.1,
                            cy + icon_sz * 0.5,
                        ),
                        issue_col,
                        0.98,
                    );
                    let issue_fmt = pick_count_fmt(
                        issues,
                        (layout.issue_text_x.1 - layout.issue_text_x.0).max(1.0),
                    );
                    draw_text(
                        issues,
                        issue_fmt,
                        rect(layout.issue_text_x.0, 0.0, layout.issue_text_x.1, height_dips),
                        issue_brush,
                    );
                }
                WidgetChipSpec::GitHubStars {
                    stars,
                    delta,
                    sparkline,
                    available,
                } => {
                    draw_card(border_rgb)?;
                    let pad = opentaskbar_ui::chip_spec::STAR_CHIP_PAD;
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
                    let star_sz = opentaskbar_ui::chip_spec::STAR_CHIP_ICON;
                    let _ = design::brand_paths::draw_path_data_logo(
                        &self.d2d_factory,
                        dc,
                        design::brand_paths::GITHUB_STAR_PATH,
                        rect(pad, cy - star_sz * 0.5, pad + star_sz, cy + star_sz * 0.5),
                        if *available { star_col } else { pal.text_secondary },
                        0.98,
                    );
                    let tx = pad + star_sz + opentaskbar_ui::chip_spec::STAR_CHIP_ICON_GAP;
                    let stars_w = measure_text_w(stars, &fmt_12_b_l);
                    let delta_w = delta
                        .as_deref()
                        .filter(|d| !d.is_empty())
                        .map_or(0.0, |d| measure_text_w(d, &fmt_10_b_l));
                    let text_w = stars_w.max(delta_w);
                    let show_spark = !sparkline.is_empty()
                        && width_dips
                            >= opentaskbar_ui::chip_spec::star_chip_width(text_w, true) - 0.5;
                    let sw = if show_spark {
                        (width_dips
                            - (tx
                                + text_w
                                + opentaskbar_ui::chip_spec::STAR_CHIP_SPARK_GAP
                                + pad))
                            .clamp(opentaskbar_ui::chip_spec::STAR_CHIP_SPARK_W, 52.0)
                    } else {
                        0.0
                    };
                    let sx = width_dips - pad - sw;
                    let text_right = if show_spark {
                        (sx - opentaskbar_ui::chip_spec::STAR_CHIP_SPARK_GAP).max(tx + 1.0)
                    } else {
                        (width_dips - pad).max(tx + 1.0)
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
                            &color_rgba(
                                pal.text_primary.0,
                                pal.text_primary.1,
                                pal.text_primary.2,
                                if is_dark { 0.05 } else { 0.04 },
                            ),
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
                    secondary_icon,
                    secondary_positive,
                    primary_mono,
                    progress,
                    heatmap_strip,
                } => {
                    draw_dev_pill(
                        *icon,
                        primary,
                        secondary.as_deref(),
                        *secondary_icon,
                        *secondary_positive,
                        *primary_mono,
                        *progress,
                        heatmap_strip.as_ref(),
                    )?;
                }
            }
            Ok(())
        })
    }
}

fn draw_live_backdrop(
    dc: &ID2D1RenderTarget,
    (width, height): (f32, f32),
    radius: f32,
    dark: bool,
    interaction: WidgetInteraction,
    (border, thickness): (Option<Rgb>, f32),
) -> Result<()> {
    let bounds = rrect(0.0, 0.0, width, height, radius);
    let ((r, g, b), alpha) =
        chip_system_colors().map_or_else(|| crate::widgets::live_scrim(dark), |(_, bg)| (bg, 1.0));
    // SAFETY: the brushes and target belong to this surface's active draw call.
    unsafe {
        draw_chip_overlay(dc, width, height, dark, interaction)?;
        let veil = dc.CreateSolidColorBrush(&color_rgba(r, g, b, alpha), None)?;
        dc.FillRoundedRectangle(&bounds, &veil);
        let (rb, gb, bb, ba, sw) = match border {
            Some((r, g, b)) if thickness > 0.0 => (r, g, b, 0.85, thickness),
            _ => {
                let pal = design::active_palette(dark);
                let (br, bg, bb) = pal.border_rgb;
                (br, bg, bb, if dark { 0.42 } else { 0.50 }, 1.0)
            }
        };
        let rim = dc.CreateSolidColorBrush(&color_rgba(rb, gb, bb, ba), None)?;
        dc.DrawRoundedRectangle(&bounds, &rim, sw, None);
    }
    Ok(())
}

fn draw_atmospheric_chip_backdrop(
    dc: &ID2D1RenderTarget,
    (width_dips, height_dips): (f32, f32),
    radius: f32,
    sky: crate::widgets::media_ambient::AmbientPalette,
    dark_sky: bool,
    interaction: WidgetInteraction,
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
        // The card already owns the rim and the configured border width.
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
fn pr_issues_divider_is_quieter_except_in_high_contrast() {
    let shared = color_rgba(0x80, 0x90, 0xa0, 0.85);
    let quiet = pr_issues_divider_color(shared, false);
    assert_eq!((quiet.r, quiet.g, quiet.b), (shared.r, shared.g, shared.b));
    assert!(quiet.a < shared.a && quiet.a >= 0.5);
    assert_eq!(pr_issues_divider_color(shared, true), shared);
}

#[test]
fn email_badge_distinguishes_unknown_from_zero() {
    assert_eq!(email_count_label(None), "–");
    assert_eq!(email_count_label(Some(0)), "0");
    assert_eq!(email_count_label(Some(14)), "14");
}

#[cfg(test)]
#[test]
fn clock_content_has_equal_margins_across_sizes() {
    for (content, minimum) in [
        (18.0 + 42.0, 76.0),
        (20.0 + 58.0, 106.0),
        (33.0 + 42.0 + 60.0, 144.0),
    ] {
        for width in [minimum, minimum + 12.0, minimum + 40.0] {
            let left = clock_inset(width, content);
            assert_eq!(left, width - (left + content));
        }
    }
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
            assert!(width - DOCK_CLOCK_PAD - second_left >= second);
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
        style: None,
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
#[test]
fn weather_compact_pill_layout_prioritizes_city_and_negative_range() {
    // Normal Turkish case ("22°C", "Ankara", "Ankara · Açık", "↑24°C ↓14°C") in 216 DIP:
    // drops the condition suffix so the city name and range both fit unclipped.
    let ankara = weather_compact_pill_layout(216.0, 36.0, 38.0, 68.0, 70.0);
    assert!(!ankara.show_condition);
    assert!(
        ankara.info_r - ankara.info_l >= 38.0,
        "full city name must fit"
    );
    assert!(
        ankara.range_r - ankara.range_l >= 70.0,
        "full range must fit"
    );
    assert!(ankara.temp_r < ankara.info_l && ankara.info_r <= ankara.range_l - 6.0);

    // Short city ("Paris", "Paris · Clear") shows both city and condition.
    let paris = weather_compact_pill_layout(216.0, 36.0, 26.0, 58.0, 70.0);
    assert!(paris.show_condition);

    // Long city + negative temps ("Afyonkarahisar", "↑-12°C ↓-24°C"): keeps full
    // negative range readable while reserving a clean slot for the city name.
    let neg = weather_compact_pill_layout(216.0, 36.0, 84.0, 120.0, 86.0);
    assert!(!neg.show_condition);
    assert!(neg.range_r - neg.range_l >= 86.0, "negative range must fit");
    assert!(
        neg.info_r - neg.info_l >= 44.0,
        "long city retains readable slot"
    );
    assert!(neg.info_r <= neg.range_l - 6.0);
}

#[cfg(test)]
#[test]
fn dock_awake_width_has_no_trailing_slack_across_off_timed_and_unlimited() {
    use crate::widgets::CaffeineMood;
    use crate::widgets::awake;

    for (height, pad, switch_w) in [(38.0, 10.0, 24.0), (48.0, 12.0, 26.0)] {
        let label_w = 38.0;
        let off_w = dock_awake_width_for(CaffeineMood::Off, label_w, height);
        let Some(switch) = awake::chip_switch_bounds(off_w, height) else {
            panic!("awake switch missing at height {height}");
        };
        let text_l = pad + awake::CHIP_ICON_WIDTH + awake::CHIP_ICON_TEXT_GAP;
        assert_eq!(switch.0 - awake::CHIP_TEXT_SWITCH_GAP - text_l, label_w);
        assert_eq!(switch.2 - switch.0, switch_w);
        assert_eq!(off_w - switch.2, pad);
        assert!(switch.0 - text_l >= 19.0);

        let timed_w = dock_awake_width_for(CaffeineMood::ActiveTimed, 18.0, height);
        let unlimited_w = dock_awake_width_for(CaffeineMood::ActiveIndefinite, 12.0, height);
        assert_eq!(
            timed_w,
            pad + awake::CHIP_ICON_WIDTH + awake::CHIP_ICON_TEXT_GAP + 18.0 + pad
        );
        assert_eq!(
            unlimited_w,
            pad + awake::CHIP_ICON_WIDTH + awake::CHIP_ICON_TEXT_GAP + 12.0 + pad
        );
        assert!(off_w > timed_w);
        assert!(timed_w > unlimited_w);
    }
    // Even an empty OFF measurement stays above the switch visibility floor.
    for height in [30.0, 42.0, 43.0, 56.0] {
        let width = dock_awake_width_for(CaffeineMood::Off, 0.0, height);
        assert!(awake::chip_switch_bounds(width, height).is_some());
    }

    // Real DirectWrite measurement + headless Direct2D pixel verification for
    // OFF ("Uyanık"), ON-timed ("1h"), and ON-unlimited ("∞").
    let engine = DcompEngine::for_previews().expect("headless preview DcompEngine");
    let height = 40.0_f32;
    let pad = awake::chip_side_pad(height);
    let dpi = 2.0_f32;
    let fmt = engine
        .cached_text_format(design::fonts::scaled_size(12.5).min(12.5 * 1.25), true, 1)
        .expect("chip text format");

    let off_spec = WidgetChipSpec::Awake {
        mood: CaffeineMood::Off,
        label: "Uyanık",
        remaining: None,
        keep_display: true,
    };
    let timed_spec = WidgetChipSpec::Awake {
        mood: CaffeineMood::ActiveTimed,
        label: "Uyanık",
        remaining: Some("1h".to_owned()),
        keep_display: true,
    };
    let unlimited_spec = WidgetChipSpec::Awake {
        mood: CaffeineMood::ActiveIndefinite,
        label: "Uyanık",
        remaining: Some("\u{221E}".to_owned()),
        keep_display: true,
    };

    let off_text_w = engine.measure_chip_text("Uyanık", &fmt, 40.0);
    let timed_text_w = engine.measure_chip_text("1h", &fmt, 40.0);
    let unlimited_text_w = engine.measure_chip_text("\u{221E}", &fmt, 40.0);

    let off_w = engine.dock_awake_width(&off_spec, 136.0, height);
    let timed_w = engine.dock_awake_width(&timed_spec, 136.0, height);
    let unlimited_w = engine.dock_awake_width(&unlimited_spec, 136.0, height);

    assert_eq!(
        off_w,
        pad + awake::chip_content_width(CaffeineMood::Off, off_text_w, height) + pad
    );
    assert_eq!(
        timed_w,
        pad + awake::chip_content_width(CaffeineMood::ActiveTimed, timed_text_w, height) + pad
    );
    assert_eq!(
        unlimited_w,
        pad + awake::chip_content_width(CaffeineMood::ActiveIndefinite, unlimited_text_w, height)
            + pad
    );
    assert!(
        off_w > timed_w + 20.0,
        "OFF ({off_w}) must be substantially wider than ON-timed ({timed_w})"
    );
    assert!(
        timed_w >= unlimited_w,
        "ON-timed ({timed_w}) should be at least as wide as ON-unlimited ({unlimited_w})"
    );
    assert!(
        off_w > unlimited_w + 25.0,
        "OFF ({off_w}) must be substantially wider than ON-unlimited ({unlimited_w})"
    );

    let ink_bounds_dips = |img: &image::RgbaImage| -> (f32, f32) {
        let mut min_x = img.width();
        let mut max_x = 0u32;
        for y in 0..img.height() {
            for x in 0..img.width() {
                if img.get_pixel(x, y).0[3] > 20 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }
        }
        assert!(min_x < max_x, "rendered chip had no visible ink");
        (min_x as f32 / dpi, (max_x + 1) as f32 / dpi)
    };

    let bgra_to_rgba = |mut img: image::RgbaImage| -> image::RgbaImage {
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        img
    };

    let render_bare = |spec: &WidgetChipSpec, w: f32| {
        bgra_to_rgba(
            engine
                .paint_widget_chip_surface(
                    spec,
                    w,
                    height,
                    dpi,
                    true,
                    WidgetInteraction::Idle,
                    None,
                    1.0,
                    ChipChrome::Bare,
                    &ChipPaintData::Live,
                    |engine, width, height, paint| {
                        engine.preview_pixels(width, height, &mut |dc| paint(dc))
                    },
                )
                .expect("bare awake chip render"),
        )
    };

    let off_bare = render_bare(&off_spec, off_w);
    let timed_bare = render_bare(&timed_spec, timed_w);
    let unlimited_bare = render_bare(&unlimited_spec, unlimited_w);

    for (name, img, w) in [
        ("off", &off_bare, off_w),
        ("on-timed", &timed_bare, timed_w),
        ("on-unlimited", &unlimited_bare, unlimited_w),
    ] {
        let (left_ink, right_ink) = ink_bounds_dips(img);
        let right_margin = w - right_ink;
        eprintln!(
            "awake {name}: width={w:.1} DIP, left_ink={left_ink:.1} DIP, right_ink={right_ink:.1} DIP, right_margin={right_margin:.1} DIP (pad={pad:.1})"
        );
        assert!(
            left_ink >= pad - 2.0 && left_ink <= pad + 4.0,
            "{name}: unexpected left margin {left_ink} DIP (pad={pad}, w={w})"
        );
        assert!(
            right_margin >= pad - 2.0 && right_margin <= pad + 4.0,
            "{name}: trailing slack detected (right margin={right_margin} DIP, pad={pad}, w={w})"
        );
    }

    // Verify rendered coffee-cup icon pixels: timed = yellow accent, unlimited = clearly red.
    let icon_band = (
        (pad * dpi) as u32,
        ((pad + awake::CHIP_ICON_WIDTH) * dpi) as u32,
    );
    let count_matching = |img: &image::RgbaImage, pred: fn([u8; 4]) -> bool| -> usize {
        let mut count = 0;
        for y in 0..img.height() {
            for x in icon_band.0..icon_band.1.min(img.width()) {
                if pred(img.get_pixel(x, y).0) {
                    count += 1;
                }
            }
        }
        count
    };
    let yellow_px = count_matching(&timed_bare, |p| {
        p[3] > 120 && p[0] > 180 && p[1] > 130 && p[2] < 100
    });
    let red_px = count_matching(&unlimited_bare, |p| {
        p[3] > 120 && p[0] > 180 && p[1] < 110 && p[2] < 110
    });
    assert!(
        yellow_px > 20,
        "expected yellow coffee-cup pixels in ON-timed render, found {yellow_px}"
    );
    assert!(
        red_px > 20,
        "expected red coffee-cup pixels in ON-unlimited render, found {red_px}"
    );
    eprintln!(
        "awake measured @ h={height}: off={off_w:.1} (text={off_text_w:.1}), on-timed(1h)={timed_w:.1} (text={timed_text_w:.1}), on-unlimited(inf)={unlimited_w:.1} (text={unlimited_text_w:.1}); icon_px yellow={yellow_px} red={red_px}"
    );

    if let Some(out_dir) = std::env::var_os("OPENTASKBAR_KEEP_AWAKE_CHECK_DIR") {
        let dir = std::path::PathBuf::from(out_dir);
        std::fs::create_dir_all(&dir).expect("create keep-awake-check dir");
        for (file, spec, w) in [
            ("off.png", &off_spec, off_w),
            ("on-timed.png", &timed_spec, timed_w),
            ("on-unlimited.png", &unlimited_spec, unlimited_w),
        ] {
            let img = bgra_to_rgba(
                engine
                    .paint_widget_chip_surface(
                        spec,
                        w,
                        height,
                        dpi,
                        true,
                        WidgetInteraction::Idle,
                        None,
                        1.0,
                        ChipChrome::FrostedPill,
                        &ChipPaintData::Live,
                        |engine, width, height, paint| {
                            engine.preview_pixels(width, height, &mut |dc| paint(dc))
                        },
                    )
                    .expect("frosted pill awake render"),
            );
            img.save(dir.join(file)).expect("save awake check png");
        }
        // Also save a mid-transition crossfade snapshot proving smooth animation.
        let mid_w = (off_w + unlimited_w) * 0.5;
        let mid_cf = opentaskbar_ui::chip_spec::AwakeChipCrossfade {
            from: opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(&off_spec)
                .expect("off visual state"),
            to: opentaskbar_ui::chip_spec::AwakeVisualState::from_spec(&unlimited_spec)
                .expect("unlimited visual state"),
            progress: 0.45,
        };
        let mid_img = bgra_to_rgba(
            engine
                .paint_widget_chip_surface(
                    &unlimited_spec,
                    mid_w,
                    height,
                    dpi,
                    true,
                    WidgetInteraction::Idle,
                    None,
                    1.0,
                    ChipChrome::FrostedPill,
                    &ChipPaintData::AwakeTransition(mid_cf),
                    |engine, width, height, paint| {
                        engine.preview_pixels(width, height, &mut |dc| paint(dc))
                    },
                )
                .expect("mid-transition awake render"),
        );
        mid_img
            .save(dir.join("transition-mid.png"))
            .expect("save transition-mid png");
    }
}

#[cfg(test)]
#[test]
fn power_mode_pill_renders_all_modes_and_themes_with_distinct_gauges() {
    use opentaskbar_ui::chip_spec::{PowerModeChipLevel, PowerModeChipTransition};

    let Ok(engine) = DcompEngine::for_previews() else {
        return;
    };
    let dpi = 2.0_f32;
    let height = 40.0_f32;

    let bgra_to_rgba = |mut img: image::RgbaImage| -> image::RgbaImage {
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        img
    };

    let measure_w =
        |spec: &WidgetChipSpec| -> f32 { engine.dock_count_chip_width(spec).unwrap_or(112.0) };

    let render_pill = |spec: &WidgetChipSpec, w: f32, is_dark: bool, data: &ChipPaintData| {
        bgra_to_rgba(
            engine
                .paint_widget_chip_surface(
                    spec,
                    w,
                    height,
                    dpi,
                    is_dark,
                    WidgetInteraction::Idle,
                    None,
                    1.0,
                    ChipChrome::FrostedPill,
                    data,
                    |engine, width, height, paint| {
                        engine.preview_pixels(width, height, &mut |dc| paint(dc))
                    },
                )
                .expect("power mode pill render"),
        )
    };

    let specs = [
        (
            "efficiency",
            WidgetChipSpec::PowerMode {
                mode: PowerModeChipLevel::Efficiency,
                appearance: opentaskbar_core::settings::PowerModeAppearance::GaugeLabel,
                color_emphasis: false,
                label: "Efficiency".into(),
                source_label: "On battery".into(),
                available: true,
            },
        ),
        (
            "balanced",
            WidgetChipSpec::PowerMode {
                mode: PowerModeChipLevel::Balanced,
                appearance: opentaskbar_core::settings::PowerModeAppearance::GaugeLabel,
                color_emphasis: false,
                label: "Balanced".into(),
                source_label: "Plugged in".into(),
                available: true,
            },
        ),
        (
            "performance",
            WidgetChipSpec::PowerMode {
                mode: PowerModeChipLevel::Performance,
                appearance: opentaskbar_core::settings::PowerModeAppearance::GaugeLabel,
                color_emphasis: false,
                label: "Performance".into(),
                source_label: "Plugged in".into(),
                available: true,
            },
        ),
    ];

    let mut dark_imgs = Vec::new();
    let mut light_imgs = Vec::new();
    for (slug, spec) in &specs {
        let w = measure_w(spec);
        assert!(
            w >= 82.0,
            "expected readable pill width for {slug}, got {w}"
        );
        let dark_img = render_pill(spec, w, true, &ChipPaintData::Live);
        let light_img = render_pill(spec, w, false, &ChipPaintData::Live);
        assert!(dark_img.as_raw().iter().any(|&b| b != 0));
        assert!(light_img.as_raw().iter().any(|&b| b != 0));
        assert_ne!(dark_img.as_raw(), light_img.as_raw());
        dark_imgs.push((*slug, w, dark_img));
        light_imgs.push((*slug, w, light_img));
    }

    // Efficiency, Balanced, and Performance must render distinct gauge/label pixels.
    assert_ne!(dark_imgs[0].2.as_raw(), dark_imgs[1].2.as_raw());
    assert_ne!(dark_imgs[1].2.as_raw(), dark_imgs[2].2.as_raw());

    let mid_w = (dark_imgs[1].1 + dark_imgs[2].1) * 0.5;
    let mid_tr = PowerModeChipTransition {
        from_label: "Balanced".into(),
        to_label: "Performance".into(),
        needle_ratio: 0.72,
        progress: 0.72,
        from_available: true,
        available: true,
    };
    let mid_img = render_pill(
        &specs[2].1,
        mid_w,
        true,
        &ChipPaintData::PowerModeTransition(mid_tr),
    );
    assert!(mid_img.as_raw().iter().any(|&b| b != 0));

    if let Some(out_dir) = std::env::var_os("OPENTASKBAR_DUMP_POWER_MODE") {
        let dir = std::path::PathBuf::from(out_dir);
        std::fs::create_dir_all(&dir).expect("create power-mode dump dir");
        for (slug, _, img) in &dark_imgs {
            img.save(dir.join(format!("pill-dark-{slug}.png")))
                .expect("save dark power mode pill png");
        }
        for (slug, _, img) in &light_imgs {
            img.save(dir.join(format!("pill-light-{slug}.png")))
                .expect("save light power mode pill png");
        }
        mid_img
            .save(dir.join("pill-dark-transition.png"))
            .expect("save transition power mode pill png");
    }
}

#[cfg(test)]
#[test]
fn power_mode_chip_anim_springs_smoothly_and_respects_reduced_motion() {
    use crate::dock::state::PowerModeChipAnim;
    use opentaskbar_ui::chip_spec::{PowerModeChipLevel, PowerModeVisualState};

    let bal = PowerModeVisualState {
        mode: PowerModeChipLevel::Balanced,
        label: "Balanced".into(),
        available: true,
    };
    let perf = PowerModeVisualState {
        mode: PowerModeChipLevel::Performance,
        label: "Performance".into(),
        available: true,
    };

    // Reduced motion snaps immediately with zero animation frames.
    assert!(PowerModeChipAnim::begin(bal.clone(), perf.clone(), 96.0, 114.0, false).is_none());

    // Smooth external mode transition settles within ~1s and stops producing frames.
    let mut w = 96.0_f32;
    let mut anim = PowerModeChipAnim::begin(bal, perf, w, 114.0, true).expect("transition");
    let mut frames = 0usize;
    while anim.step(&mut w, 1.0 / 60.0) {
        frames += 1;
        assert!(
            frames < 120,
            "power mode chip animation must settle promptly"
        );
    }
    assert!(frames >= 5, "expected smooth multi-frame spring");
    assert!((w - 114.0).abs() < 0.5);
    assert!((anim.needle_ratio - PowerModeChipLevel::Performance.gauge_ratio()).abs() < 0.01);
}

#[cfg(test)]
#[test]
fn awake_chip_transition_animates_smoothly_and_respects_reduced_motion() {
    use crate::dock::state::AwakeChipTransition;
    use crate::widgets::CaffeineMood;
    use opentaskbar_ui::chip_spec::AwakeVisualState;

    let off = AwakeVisualState {
        mood: CaffeineMood::Off,
        text: "Uyanık".to_owned(),
    };
    let on_timed = AwakeVisualState {
        mood: CaffeineMood::ActiveTimed,
        text: "1h".to_owned(),
    };
    let on_unlimited = AwakeVisualState {
        mood: CaffeineMood::ActiveIndefinite,
        text: "\u{221E}".to_owned(),
    };

    // Reduced motion returns None immediately so the caller snaps without frames.
    assert!(
        AwakeChipTransition::begin(off.clone(), on_timed.clone(), 117.0, 56.0, false).is_none()
    );

    // OFF -> ON-timed shrinks smoothly without jumping or overshooting.
    let mut width = 117.0_f32;
    let mut anim = AwakeChipTransition::begin(off.clone(), on_timed.clone(), width, 56.0, true)
        .expect("shrink transition");
    assert_eq!(anim.window_reserve(width), 0.0);
    let mut frames = 0usize;
    let mut prev_w = width;
    let mut prev_t = anim.content_t;
    while anim.step(&mut width, 1.0 / 60.0) {
        frames += 1;
        assert!(frames < 60, "shrink transition did not settle within 1s");
        assert!(width <= prev_w + 1.0e-3, "shrink must be monotonic");
        assert!(
            width >= 56.0 - 1.0e-3,
            "critically damped spring must not overshoot"
        );
        assert!(
            anim.content_t >= prev_t - 1.0e-4,
            "content progress must be monotonic"
        );
        prev_w = width;
        prev_t = anim.content_t;
    }
    assert!(
        frames >= 5,
        "transition must span multiple frames, not jump"
    );
    assert!((width - 56.0).abs() < 0.25);
    assert!((anim.content_t - 1.0).abs() < 0.01);

    // ON-unlimited -> OFF grows smoothly and reserves target HWND width up front.
    let mut width = 48.0_f32;
    let mut anim = AwakeChipTransition::begin(on_unlimited, off.clone(), width, 117.0, true)
        .expect("grow transition");
    assert!((anim.window_reserve(width) - 69.0).abs() < 0.01);
    let mut grow_frames = 0usize;
    let mut prev_w = width;
    while anim.step(&mut width, 1.0 / 60.0) {
        grow_frames += 1;
        assert!(grow_frames < 60, "grow transition did not settle within 1s");
        assert!(width >= prev_w - 1.0e-3, "grow must be monotonic");
        assert!(
            width <= 117.0 + 1.0e-3,
            "critically damped spring must not overshoot"
        );
        prev_w = width;
    }
    assert!(
        grow_frames >= 5,
        "grow transition must span multiple frames"
    );
    assert!((width - 117.0).abs() < 0.25);

    // Mid-flight reversal swaps from/to cleanly and settles back at the original width.
    let mut width = 117.0_f32;
    let mut anim = AwakeChipTransition::begin(off.clone(), on_timed.clone(), width, 56.0, true)
        .expect("retarget transition");
    for _ in 0..4 {
        assert!(anim.step(&mut width, 1.0 / 60.0));
    }
    assert!(width < 110.0 && width > 60.0);
    anim.retarget(off.clone(), 117.0);
    assert_eq!(anim.to, off);
    let mut rev_frames = 0usize;
    while anim.step(&mut width, 1.0 / 60.0) {
        rev_frames += 1;
        assert!(rev_frames < 60, "reversed transition did not settle");
    }
    assert!((width - 117.0).abs() < 0.25);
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
    fn finance_price_variants_go_from_precise_to_whole() {
        assert_eq!(
            finance_price_variants("51,2074"),
            ["51,2074", "51,20", "51,2", "51"]
        );
        assert_eq!(
            finance_price_variants("1.469,1632"),
            ["1.469,1632", "1.469,16", "1.469,1", "1.469"]
        );
        assert_eq!(
            finance_price_variants("$47.570,50"),
            ["$47.570,50", "$47.570,5", "$47.570"]
        );
        assert_eq!(finance_price_variants("425"), ["425"]);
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
        assert_eq!(pill.delta, Some("+0.2%"));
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

    #[test]
    fn stacked_github_heatmap_fits_three_rows_by_ten_columns() {
        let layout = stacked_heatmap_layout(32.0, 146.0, 38.0, 3, 10);
        assert!(layout.cell >= 3.0 && layout.cell <= 7.5);
        assert!(layout.origin_x >= 32.0);
        assert!(layout.origin_x + layout.grid_w <= 147.0);
        assert!(layout.origin_y >= 0.0);
        assert!(layout.origin_y + layout.grid_h <= 38.0);

        let compact = stacked_heatmap_layout(10.0, 92.0, 36.0, 3, 10);
        assert!(compact.cell >= 3.0);
        assert!(compact.origin_x + compact.grid_w <= 93.0);
        assert!(compact.origin_y + compact.grid_h <= 36.0);
    }

    #[test]
    fn pr_issues_leads_with_mark_only_when_wide_chip_has_extra_room() {
        use opentaskbar_ui::chip_spec::{pr_issues_chip_layout, pr_issues_chip_width};

        let tight_w = pr_issues_chip_width(8.0, 8.0);
        assert!(pr_issues_chip_layout(tight_w, 8.0, 8.0).logo_x.is_none());
        assert!(pr_issues_chip_layout(104.0, 8.0, 8.0).logo_x.is_none());
        assert!(pr_issues_chip_layout(125.0, 8.0, 8.0).logo_x.is_none());
        assert!(pr_issues_chip_layout(126.0, 8.0, 8.0).logo_x.is_some());
        assert!(pr_issues_chip_layout(148.0, 8.0, 8.0).logo_x.is_some());
        // Wide counts that reach >= 126 DIP on their own do not inject the mark and clip digits.
        let wide_counts_w = pr_issues_chip_width(32.0, 32.0);
        assert!(wide_counts_w >= 126.0);
        assert!(
            pr_issues_chip_layout(wide_counts_w, 32.0, 32.0)
                .logo_x
                .is_none()
        );
    }

    #[test]
    fn social_chip_width_matches_paint_chrome_with_zero_overflow() {
        // Matches paint.rs Social / SocialFollowers layout: tx = 39.0, right inset = 8.0.
        const TX: f32 = 39.0;
        const RIGHT_INSET: f32 = 8.0;
        assert_eq!(TX + RIGHT_INSET, crate::widgets::SOCIAL_CHIP_CHROME_DIPS);

        for (handle, value, dual, min_w, max_w) in [
            ("@x", "12  |  48", true, 104.0, 136.0),
            ("@opentaskbar_dev", "1,2Mn  |  48,2B", true, 104.0, 136.0),
            ("", "–  |  –", true, 104.0, 136.0),
            ("@denizplays", "48,2B", false, 96.0, 128.0),
            ("", "–", false, 96.0, 128.0),
        ] {
            let width = crate::widgets::social_chip_width_dips(handle, value, dual);
            assert!(
                (min_w..=max_w).contains(&width),
                "social width {width} out of [{min_w}, {max_w}] for {handle}/{value}"
            );
            let text_right = width - RIGHT_INSET;
            assert!(
                text_right > TX,
                "social chip text rect must have positive width for {handle}/{value}"
            );
        }
    }

    #[test]
    fn pr_issues_layout_keeps_icons_divider_and_counts_inside_bounds() {
        use opentaskbar_ui::chip_spec::{pr_issues_chip_layout, pr_issues_chip_width};

        for (pr_w, issue_w) in [(8.0_f32, 8.0), (15.0, 22.0), (28.0, 28.0)] {
            let natural = pr_issues_chip_width(pr_w, issue_w);
            for width in [natural * 0.84, natural, 148.0] {
                let layout = pr_issues_chip_layout(width, pr_w, issue_w);
                if let Some((lx0, lx1)) = layout.logo_x {
                    assert!(lx0 >= 0.0 && lx1 > lx0);
                    assert!(lx1 < layout.pr_icon_x.0);
                }
                assert!(layout.pr_icon_x.0 >= 0.0);
                assert!(layout.pr_icon_x.1 > layout.pr_icon_x.0);
                assert!(layout.pr_icon_x.1 < layout.pr_text_x.0);
                assert!(layout.pr_text_x.1 < layout.div_x);
                assert!(layout.div_x < layout.issue_icon_x.0);
                assert!(layout.issue_icon_x.1 > layout.issue_icon_x.0);
                assert!(layout.issue_icon_x.1 < layout.issue_text_x.0);
                assert!(layout.issue_text_x.1 <= width + 0.01);
            }
            // At natural width, leading and trailing padding match exactly.
            let layout = pr_issues_chip_layout(natural, pr_w, issue_w);
            assert!((layout.pr_icon_x.0 - (natural - layout.issue_text_x.1)).abs() < 1e-4);
            assert!(((layout.pr_text_x.1 - layout.pr_text_x.0) - pr_w).abs() < 1e-4);
            assert!(((layout.issue_text_x.1 - layout.issue_text_x.0) - issue_w).abs() < 1e-4);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StackedHeatmapLayout {
    cell: f32,
    gap: f32,
    grid_w: f32,
    grid_h: f32,
    origin_x: f32,
    origin_y: f32,
    radius: f32,
}

fn stacked_heatmap_layout(
    strip_left: f32,
    strip_right: f32,
    height_dips: f32,
    rows: usize,
    cols: usize,
) -> StackedHeatmapLayout {
    let gap = 2.0_f32;
    let avail_w = (strip_right - strip_left).max(20.0);
    let avail_h = (height_dips - 12.0).max(12.0);
    let cell = ((avail_w - gap * (cols.saturating_sub(1) as f32)) / cols.max(1) as f32)
        .min((avail_h - gap * (rows.saturating_sub(1) as f32)) / rows.max(1) as f32)
        .clamp(3.0, 7.5);
    let grid_w = cell * cols as f32 + gap * (cols.saturating_sub(1) as f32);
    let grid_h = cell * rows as f32 + gap * (rows.saturating_sub(1) as f32);
    let origin_x = (strip_left + ((avail_w - grid_w) * 0.5).max(0.0)).round();
    let origin_y = ((height_dips - grid_h) * 0.5).round();
    let radius = (cell * 0.24).clamp(1.0, 2.0);
    StackedHeatmapLayout {
        cell,
        gap,
        grid_w,
        grid_h,
        origin_x,
        origin_y,
        radius,
    }
}

#[cfg(test)]
#[test]
fn screen_time_pill_renders_in_both_themes() {
    let engine = DcompEngine::for_previews().expect("headless preview");
    let spec = opentaskbar_widgets_ui::screen_time::sample_screen_time_chip_spec();
    let width = engine.dock_count_chip_width(&spec).expect("content sized");
    for (theme, dark) in [("dark", true), ("light", false)] {
        let mut image = engine
            .paint_widget_chip_surface(
                &spec,
                width,
                40.0,
                2.0,
                dark,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::FrostedPill,
                &ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("render screen time pill");
        assert!(image.pixels().any(|p| p[3] > 200));
        if let Some(dir) = std::env::var_os("OPENTASKBAR_DUMP_SCREEN_TIME") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).expect("create preview directory");
            for pixel in image.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            image
                .save(dir.join(format!("pill-{theme}.png")))
                .expect("save pill preview");
        }
    }
}

#[test]
fn styled_ai_chips_render_for_every_provider_in_both_themes() {
    use opentaskbar_core::settings::{AiWidgetFamily, DockSettings};
    use opentaskbar_widgets::telemetry::AiPercentMode;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let font = design::fonts::scaled_size(1.0);
    let dump = std::env::var_os("OPENTASKBAR_DUMP_AI_STYLES").map(std::path::PathBuf::from);
    if let Some(dir) = &dump {
        std::fs::create_dir_all(dir).expect("create preview directory");
    }
    let dual = |id, dark, used: &[(&str, Option<f32>, &str)]| WidgetChipSpec::AiDual {
        provider_id: id,
        brand_color: Some(crate::widgets::ai_provider_color_for_theme(id, dark)),
        rows: used
            .iter()
            .map(|(label, used, reset)| {
                let color = design::level_color(
                    &design::active_palette(dark),
                    1.0 - used.unwrap_or_default(),
                );
                ((*label).to_owned(), *used, color, (*reset).to_owned())
            })
            .collect(),
        session_row: 0,
        percent: AiPercentMode::Off,
    };
    let balance = |id, name, value: &str, credit_ratio, dark| WidgetChipSpec::AiBalance {
        credit_ratio,
        provider_id: id,
        name,
        brand_color: crate::widgets::ai_provider_color_for_theme(id, dark),
        value_text: value.to_owned(),
    };
    for dark in [true, false] {
        let copilot = |used: Option<f32>| WidgetChipSpec::AiCopilot {
            value_text: used.map_or_else(
                || "–".to_owned(),
                |used| crate::widgets::format_percent(((1.0 - used) * 100.0).round() as u32),
            ),
            meta_text: if used.is_some() { "01-04" } else { "Sign in" }.to_owned(),
            used,
            bar_color: design::active_palette(dark).accent,
        };
        let samples = [
            (
                "claude",
                dual(
                    "aiusage_claude",
                    dark,
                    &[("5h", Some(0.78), "1h 24m"), ("7d", Some(0.42), "3d 4h")],
                ),
            ),
            (
                "codex-unused",
                dual(
                    "aiusage_codex",
                    dark,
                    &[("5h", Some(0.0), "4h 59m"), ("7d", Some(1.0), "6d 2h")],
                ),
            ),
            (
                "codex-missing",
                dual(
                    "aiusage_codex",
                    dark,
                    &[("5h", None, "–"), ("7d", None, "–")],
                ),
            ),
            (
                "cursor",
                dual("aiusage_cursor", dark, &[("30d", Some(0.64), "01-04")]),
            ),
            ("copilot", copilot(Some(0.32))),
            ("copilot-missing", copilot(None)),
            (
                "openrouter",
                balance(
                    "aiusage_openrouter",
                    "OpenRouter",
                    "$14.60",
                    Some(0.73),
                    dark,
                ),
            ),
            (
                "ollama",
                balance("aiusage_ollama", "Ollama", "$6.20", Some(0.31), dark),
            ),
            (
                "ollama-windows",
                dual(
                    "aiusage_ollama",
                    dark,
                    &[("5h", Some(0.2), "2h 5m"), ("7d", Some(0.55), "5d 1h")],
                ),
            ),
            (
                "deepseek",
                balance("aiusage_deepseek", "DeepSeek", "104.20 CNY", None, dark),
            ),
            (
                "kimi-missing",
                balance("aiusage_kimi", "Kimi", "–", None, dark),
            ),
        ];
        for (name, base) in samples {
            let id = opentaskbar_ui::ai_style::AiStyleView::from_spec(&base)
                .expect("AI spec")
                .provider_id;
            let family = AiWidgetFamily::for_widget(id).expect("styled provider");
            assert!(
                DockSettings::default()
                    .ai_widget_style(id)
                    .appearance
                    .is_original()
            );
            for &appearance in &family.appearances()[1..] {
                let spec = WidgetChipSpec::AiStyled {
                    base: Box::new(base.clone()),
                    appearance,
                    show_reset: true,
                };
                let natural = engine.dock_count_chip_width(&spec).expect("content sized");
                assert!(
                    natural > 60.0 && natural < 290.0 * font.max(1.0),
                    "{name} {appearance:?}: {natural}"
                );
                for (tier, width, height) in [
                    ("full", natural, 40.0),
                    ("narrow", (natural * 0.82).floor(), 40.0),
                    ("short", natural, 28.0),
                ] {
                    let mut image = engine
                        .paint_widget_chip_surface(
                            &spec,
                            width,
                            height,
                            2.0,
                            dark,
                            WidgetInteraction::Idle,
                            None,
                            1.0,
                            ChipChrome::FrostedPill,
                            &ChipPaintData::Live,
                            |engine, width, height, paint| {
                                engine.preview_pixels(width, height, &mut |dc| paint(dc))
                            },
                        )
                        .expect("render styled AI chip");
                    let body = image
                        .enumerate_pixels()
                        .filter(|(x, _, p)| *x > 70 && p[3] > 200)
                        .count();
                    assert!(body > 20, "{name} {appearance:?} {tier} painted no content");
                    if let Some(dir) = &dump {
                        for pixel in image.pixels_mut() {
                            pixel.0.swap(0, 2);
                        }
                        let theme = if dark { "dark" } else { "light" };
                        image
                            .save(dir.join(format!("{theme}_{name}_{appearance:?}_{tier}.png")))
                            .expect("save preview");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
fn render_with_system_colors(
    engine: &DcompEngine,
    spec: &WidgetChipSpec,
    dark: bool,
    pair: (Rgb, Rgb),
) -> image::RgbaImage {
    let width = engine.dock_count_chip_width(spec).unwrap_or(140.0);
    render_sized_with_system_colors(engine, spec, width, &ChipPaintData::Live, dark, pair)
}

#[cfg(test)]
fn render_sized_with_system_colors(
    engine: &DcompEngine,
    spec: &WidgetChipSpec,
    width: f32,
    data: &ChipPaintData,
    dark: bool,
    pair: (Rgb, Rgb),
) -> image::RgbaImage {
    assert!(
        spec.can_follow_system_colors(),
        "the surface key misses the system pair"
    );
    let _colors = TestSystemColors::set(Some(pair));
    engine
        .paint_widget_chip_surface(
            spec,
            width,
            40.0,
            2.0,
            dark,
            WidgetInteraction::Idle,
            None,
            1.0,
            ChipChrome::FrostedPill,
            data,
            |engine, width, height, paint| {
                engine.preview_pixels(width, height, &mut |dc| paint(dc))
            },
        )
        .expect("high contrast render")
}

/// Paints `spec` in yellow on navy and fails on any other colour inside the card. Every
/// blend of the pair has equal red and green, and blue falls as red rises, so a leftover
/// theme gray, accent or brand colour is visible.
#[cfg(test)]
fn assert_only_system_pair(engine: &DcompEngine, spec: &WidgetChipSpec, context: &str) {
    let image = render_with_system_colors(engine, spec, true, TEST_CONTRAST_PAIR);
    assert_image_only_system_pair(&image, context);
}

/// Yellow on navy.
#[cfg(test)]
const TEST_CONTRAST_PAIR: (Rgb, Rgb) = ((255, 255, 0), (0, 0, 128));

#[cfg(test)]
fn assert_image_only_system_pair(image: &image::RgbaImage, context: &str) {
    let (w, h) = image.dimensions();
    let radius = f64::from(h.min(w)) * 0.5;
    let mut lit = 0;
    for (x, y, pixel) in image.enumerate_pixels() {
        // The outer pixels belong to the shared card rim and rounded corners.
        let (x_mid, y_mid) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let from_cap = x_mid - x_mid.clamp(radius, f64::from(w) - radius);
        let from_row = y_mid - y_mid.clamp(radius, f64::from(h) - radius);
        if from_cap.hypot(from_row) > radius - 6.0 {
            continue;
        }
        let [b, g, r, a] = pixel.0.map(i32::from);
        assert_eq!(a, 255, "{context} leaves a translucent card");
        assert!(
            (r - g).abs() <= 2 && (b - (128 - r / 2)).abs() <= 3,
            "{context} paints {:?} at {x},{y}",
            (r, g, b)
        );
        lit += u32::from(r > 200);
    }
    assert!(lit > 40, "{context} keeps readable system ink");
}

#[test]
fn high_contrast_ai_looks_use_only_the_system_pair() {
    use opentaskbar_core::settings::AiWidgetFamily;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let window = |label: &str, used, color| (label.to_owned(), used, color, "2h 5m".to_owned());
    for (id, base) in [
        (
            "aiusage_claude",
            WidgetChipSpec::AiDual {
                provider_id: "aiusage_claude",
                brand_color: Some((217, 119, 87)),
                rows: vec![
                    window("5h", Some(0.4), (42, 181, 138)),
                    window("7d", Some(0.9), (229, 89, 89)),
                ],
                session_row: 0,
                percent: opentaskbar_widgets::telemetry::AiPercentMode::Off,
            },
        ),
        (
            "aiusage_openrouter",
            WidgetChipSpec::AiBalance {
                credit_ratio: Some(0.3),
                provider_id: "aiusage_openrouter",
                name: "OpenRouter",
                brand_color: (100, 103, 242),
                value_text: "$6.20".into(),
            },
        ),
    ] {
        let family = AiWidgetFamily::for_widget(id).expect("styled provider");
        for &appearance in &family.appearances()[1..] {
            let spec = WidgetChipSpec::AiStyled {
                base: Box::new(base.clone()),
                appearance,
                show_reset: true,
            };
            assert_only_system_pair(&engine, &spec, &format!("{id} {appearance:?}"));
        }
    }
}

#[test]
fn high_contrast_power_mode_uses_only_the_system_pair() {
    use opentaskbar_core::settings::PowerModeAppearance;
    use opentaskbar_ui::chip_spec::PowerModeChipLevel;

    let engine = DcompEngine::for_previews().expect("headless preview");
    for appearance in PowerModeAppearance::ALL {
        for color_emphasis in [false, true] {
            let spec = WidgetChipSpec::PowerMode {
                mode: PowerModeChipLevel::Balanced,
                appearance,
                color_emphasis,
                label: "Balanced".into(),
                source_label: "Plugged in".into(),
                available: true,
            };
            let context = format!("{appearance:?} emphasis={color_emphasis}");
            assert_only_system_pair(&engine, &spec, &context);
        }
    }
}

/// Expanded details come after a chip with its own controls: the chip itself is painted
/// exactly as before, so what is clicked stays where it is drawn.
#[test]
fn expanded_details_follow_an_unchanged_chip() {
    use opentaskbar_core::settings::{ChipLook, PowerModeAppearance};
    use opentaskbar_ui::chip_look::{ChipLookData, ChipTail};
    use opentaskbar_ui::chip_spec::PowerModeChipLevel;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let chip = WidgetChipSpec::PowerMode {
        mode: PowerModeChipLevel::Balanced,
        appearance: PowerModeAppearance::ALL[0],
        color_emphasis: false,
        label: "Balanced".into(),
        source_label: "Plugged in".into(),
        available: true,
    };
    let expanded = WidgetChipSpec::Styled {
        base: Box::new(chip.clone()),
        look: ChipLook::Original,
        data: ChipLookData::Extended(ChipTail {
            details: vec![("Status".into(), "Plugged in".into())],
            actions: Vec::new(),
        }),
    };
    let render = |spec: &WidgetChipSpec, width: f32| {
        render_sized_with_system_colors(
            &engine,
            spec,
            width,
            &ChipPaintData::Live,
            true,
            TEST_CONTRAST_PAIR,
        )
    };

    assert_eq!(engine.chip_extension_width(&chip), 0.0);
    let tail = engine.chip_extension_width(&expanded);
    assert!(tail > 20.0, "{tail}");
    let width = 140.0;
    let (plain, wide) = (render(&chip, width), render(&expanded, width + tail));
    assert_eq!(plain.height(), wide.height());
    assert!(wide.width() > plain.width());
    // The rim and the rounded ends belong to the shared card.
    let cap = plain.height() / 2;
    for y in 8..plain.height() - 8 {
        for x in cap..plain.width() - cap {
            let (before, after) = (plain.get_pixel(x, y).0, wide.get_pixel(x, y).0);
            assert!(
                before.iter().zip(after).all(|(a, b)| a.abs_diff(b) <= 2),
                "{before:?} became {after:?} at {x},{y}"
            );
        }
    }
    let details = (8..wide.height() - 8)
        .flat_map(|y| (plain.width()..wide.width() - 8).map(move |x| (x, y)))
        .filter(|&(x, y)| wide.get_pixel(x, y).0[2] > 200)
        .count();
    assert!(details > 40, "the details are not readable");
    assert_image_only_system_pair(&wide, "expanded power mode");

    // Without room for both, the chip keeps its whole surface.
    let narrow = 60.0;
    assert!(narrow - tail < 48.0);
    assert_eq!(render(&chip, narrow), render(&expanded, narrow));
}

/// Pixels a chip changes when its interaction does, as the first and last column.
#[cfg(test)]
fn changed_columns(before: &image::RgbaImage, after: &image::RgbaImage) -> Option<(u32, u32)> {
    let changed =
        |x: &u32| (0..before.height()).any(|y| before.get_pixel(*x, y) != after.get_pixel(*x, y));
    Some((
        (0..before.width()).find(changed)?,
        (0..before.width()).rev().find(changed)?,
    ))
}

/// The button under the pointer or the keyboard focus is highlighted where it is drawn, in
/// the user's order and behind the chip alike.
#[test]
fn reordered_and_tail_buttons_are_highlighted_in_place() {
    use opentaskbar_core::settings::{ChipLook, QuickSettingsGroup};
    use opentaskbar_ui::chip_look::{ChipLookData, ChipTail, TailAction};

    let engine = DcompEngine::for_previews().expect("headless preview");
    // The whole chip answers the pointer, so the image at rest is hovered as well.
    let render = |spec: &WidgetChipSpec, width: f32, sub: Option<u8>| {
        engine
            .paint_widget_chip_surface(
                spec,
                width,
                40.0,
                2.0,
                true,
                WidgetInteraction::Hovered(sub),
                None,
                1.0,
                ChipChrome::FrostedPill,
                &ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("hovered chip")
    };

    let order = [
        QuickSettingsGroup::Panel,
        QuickSettingsGroup::NightLight,
        QuickSettingsGroup::Bluetooth,
        QuickSettingsGroup::WiFi,
    ];
    let controls = WidgetChipSpec::QuickSettings {
        pills: [false; 3].map(|on| (String::new(), on)),
        order,
    };
    let rest = render(&controls, 216.0, None);
    let zones = crate::dock::layout::quick_settings_layout(216.0, &order).zones;
    for (zone, (left, right)) in zones.into_iter().enumerate() {
        let hovered = render(&controls, 216.0, Some(zone as u8));
        let (first, last) = changed_columns(&rest, &hovered).expect("a highlight");
        let scale = rest.width() as f32 / 216.0;
        assert!(
            first as f32 >= left * scale - 1.5 && last as f32 <= right * scale + 1.5,
            "zone {zone}: {first}..{last}"
        );
    }

    let actions = vec![TailAction::CopyScreenshot, TailAction::OpenScreenshotFolder];
    let expanded = WidgetChipSpec::Styled {
        base: Box::new(WidgetChipSpec::Screenshot {
            region_label: "Region",
            window_label: "Window",
            fullscreen_label: "Full screen",
        }),
        look: ChipLook::Original,
        data: ChipLookData::Extended(ChipTail {
            details: vec![(String::new(), "Screenshot_1.png".into())],
            actions: actions.clone(),
        }),
    };
    let (body, tail) = (150.0, engine.chip_extension_width(&expanded));
    let rest = render(&expanded, body + tail, None);
    let scale = rest.width() as f32 / (body + tail);
    for action in actions {
        let hovered = render(&expanded, body + tail, Some(action.zone()));
        let (first, last) = changed_columns(&rest, &hovered).expect("a highlight");
        let (left, right) = expanded
            .tail()
            .and_then(|tail_data| tail_data.action_bounds(action, tail))
            .expect("bounds");
        assert!(
            first as f32 >= (body + left) * scale - 1.5
                && last as f32 <= (body + right) * scale + 1.5,
            "{action:?}: {first}..{last}"
        );
    }
}

/// `spec` with its parts in the order the user gave them.
#[cfg(test)]
fn arranged(
    id: &str,
    spec: WidgetChipSpec,
    parts: &[opentaskbar_core::settings::ChipPart],
) -> WidgetChipSpec {
    let mut settings = opentaskbar_core::settings::DockSettings::default();
    let layout = opentaskbar_core::settings::ChipPartLayout::from_parts(parts, &[]);
    settings.set_chip_part_layout(id, Some(layout.expect("visible parts")));
    crate::widgets::personalize::personalize(id, spec, &settings, false)
}

/// An arranged chip keeps the transitions of the original one: they start and end with the
/// chip at rest, and only what changes fades in between.
#[test]
fn arranged_chips_ease_between_their_resting_states() {
    use crate::widgets::CaffeineMood;
    use opentaskbar_core::settings::{ChipPart, PowerModeAppearance};
    use opentaskbar_ui::chip_spec::{
        AwakeChipCrossfade, AwakeVisualState, PowerModeChipLevel, PowerModeChipTransition,
    };

    let engine = DcompEngine::for_previews().expect("headless preview");
    let parts = [
        ChipPart::Graph,
        ChipPart::Value,
        ChipPart::Icon,
        ChipPart::Text,
    ];
    let power = |mode, label: &str, available| {
        let chip = WidgetChipSpec::PowerMode {
            mode,
            appearance: PowerModeAppearance::GaugeLabel,
            color_emphasis: false,
            label: label.into(),
            source_label: "Plugged in".into(),
            available,
        };
        arranged("powermode", chip, &parts)
    };
    let awake = |mood, remaining: Option<&str>| {
        let chip = WidgetChipSpec::Awake {
            mood,
            label: "Awake",
            remaining: remaining.map(str::to_owned),
            keep_display: false,
        };
        arranged("awake", chip, &parts)
    };
    let (saver, best) = (
        PowerModeChipLevel::Efficiency,
        PowerModeChipLevel::Performance,
    );
    let changes = [
        (
            power(saver, "Saver", true),
            power(best, "Performance", true),
        ),
        (power(saver, "–", false), power(best, "Performance", true)),
        (
            awake(CaffeineMood::Off, None),
            awake(CaffeineMood::ActiveTimed, Some("2h")),
        ),
        (
            awake(CaffeineMood::ActiveTimed, Some("2h")),
            awake(CaffeineMood::Off, None),
        ),
    ];
    let motion = |from: &WidgetChipSpec, to: &WidgetChipSpec, progress: f32| match (
        from.unstyled(),
        to.unstyled(),
    ) {
        (
            WidgetChipSpec::PowerMode {
                mode,
                label,
                available,
                ..
            },
            WidgetChipSpec::PowerMode {
                mode: to_mode,
                label: to_label,
                available: to_available,
                ..
            },
        ) => {
            let (start, end) = (mode.gauge_ratio(), to_mode.gauge_ratio());
            ChipPaintData::PowerModeTransition(PowerModeChipTransition {
                from_label: label.clone(),
                to_label: to_label.clone(),
                needle_ratio: start + (end - start) * progress,
                progress,
                from_available: *available,
                available: *to_available,
            })
        }
        _ => ChipPaintData::AwakeTransition(AwakeChipCrossfade {
            from: AwakeVisualState::from_spec(from.unstyled()).expect("from state"),
            to: AwakeVisualState::from_spec(to.unstyled()).expect("to state"),
            progress,
        }),
    };
    let render = |spec: &WidgetChipSpec, width: f32, data: &ChipPaintData| {
        render_sized_with_system_colors(&engine, spec, width, data, true, TEST_CONTRAST_PAIR)
    };
    let close = |a: &image::RgbaImage, b: &image::RgbaImage| {
        a.dimensions() == b.dimensions()
            && a.as_raw()
                .iter()
                .zip(b.as_raw())
                .filter(|(a, b)| a.abs_diff(**b) > 24)
                .count()
                < 40
    };
    for (from, to) in &changes {
        let width = |spec: &WidgetChipSpec| engine.dock_count_chip_width(spec).expect("width");
        let (old, new) = (width(from), width(to));
        // The painter is given the new chip and the way it came from.
        let start = render(to, old, &motion(from, to, 0.0));
        let half = render(to, (old + new) * 0.5, &motion(from, to, 0.5));
        let end = render(to, new, &motion(from, to, 1.0));
        let live = &ChipPaintData::Live;
        assert!(close(&start, &render(from, old, live)), "{from:?}");
        assert!(close(&end, &render(to, new, live)), "{to:?}");
        let context = format!("{from:?} halfway");
        assert_image_only_system_pair(&half, &context);
        assert!(!close(&half, &render(to, (old + new) * 0.5, live)));
    }
}

/// The bars of an arranged battery chip follow the springs, and only a charging device
/// shows the sheen.
#[test]
fn arranged_battery_bars_move_and_show_the_charging_sheen() {
    use opentaskbar_core::settings::{ChipPart, WirelessBatteryAppearance};
    use opentaskbar_ui::chip_spec::{
        BluetoothChipDevice, WirelessBatterySizeTier, WirelessChipMotionState, WirelessChipState,
    };

    let engine = DcompEngine::for_previews().expect("headless preview");
    let chip = |state| {
        let device = BluetoothChipDevice {
            id: String::new(),
            name: "Headset".into(),
            kind: opentaskbar_widgets::telemetry::BluetoothDeviceKind::Headphones,
            is_earbuds: false,
            percent: 90,
            state,
            classic_low: false,
            coarse: false,
        };
        let chip = WidgetChipSpec::Bluetooth {
            appearance: WirelessBatteryAppearance::RingPercent,
            tier: WirelessBatterySizeTier::Medium,
            devices: vec![device],
        };
        arranged(
            "bluetoothbattery",
            chip,
            &[ChipPart::Graph, ChipPart::Value],
        )
    };
    let render = |spec: &WidgetChipSpec, level: f32, charge_sheen| {
        let motion = WirelessChipMotionState {
            ratios: [level, 0.0, 0.0, 0.0, 0.0, 0.0],
            switch_alpha: 1.0,
            charge_sheen,
        };
        let width = engine.dock_count_chip_width(spec).expect("width");
        engine
            .paint_widget_chip_surface(
                spec,
                width,
                40.0,
                2.0,
                true,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::FrostedPill,
                &ChipPaintData::WirelessMotion(motion),
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("battery render")
    };
    let normal = chip(WirelessChipState::Normal);
    let charging = chip(WirelessChipState::Charging);
    assert_ne!(render(&normal, 0.2, None), render(&normal, 0.9, None));
    assert_eq!(render(&normal, 0.9, Some(0.5)), render(&normal, 0.9, None));
    let sheen = render(&charging, 0.9, Some(0.5));
    let still = render(&charging, 0.9, None);
    assert_ne!(sheen, still);
    // The sheen stays on the filled bar, left of the reading.
    let changed = sheen
        .enumerate_pixels()
        .filter(|(x, y, pixel)| *pixel != still.get_pixel(*x, *y))
        .map(|(x, y, _)| (x, y))
        .collect::<Vec<_>>();
    let (bar_end, middle) = ((12.0 + 34.0) * 2.0, still.height() / 2);
    assert!(
        changed
            .iter()
            .all(|&(x, y)| (x as f32) <= bar_end && y.abs_diff(middle) <= 5)
    );
}

#[test]
fn high_contrast_resource_looks_use_only_the_system_pair() {
    use opentaskbar_core::settings::{
        NetSpeedAppearance, OpenCodeAppearance, StorageAppearance, SystemStatsAppearance,
    };
    use opentaskbar_ui::chip_spec::{StorageChipEntry, SystemStatColumn};

    let engine = DcompEngine::for_previews().expect("headless preview");
    let check = |spec: &WidgetChipSpec, width: f32, context: &str| {
        let data = ChipPaintData::Live;
        let image =
            render_sized_with_system_colors(&engine, spec, width, &data, true, TEST_CONTRAST_PAIR);
        assert_image_only_system_pair(&image, context);
    };
    for appearance in [
        NetSpeedAppearance::Stacked,
        NetSpeedAppearance::Horizontal,
        NetSpeedAppearance::DirectionBars,
        NetSpeedAppearance::CompactColumns,
        NetSpeedAppearance::FilledCapsule,
        NetSpeedAppearance::SingleFocus,
    ] {
        let spec = WidgetChipSpec::NetSpeed {
            down: "12.4 MB/s".into(),
            up: "820 KB/s".into(),
            down_history: vec![0.2, 0.8, 0.5],
            up_history: vec![0.1, 0.3, 0.2],
            compact: false,
            appearance,
            show_icon: true,
            down_ratio: 0.7,
            up_ratio: 0.3,
            down_dominant: true,
        };
        check(&spec, 180.0, &format!("network {appearance:?}"));
    }
    for appearance in [
        OpenCodeAppearance::Focus,
        OpenCodeAppearance::Rings,
        OpenCodeAppearance::Columns,
        OpenCodeAppearance::Capsules,
        OpenCodeAppearance::Reset,
    ] {
        let column = |label: &str, used: f32, color| {
            (
                label.to_owned(),
                "82%".to_owned(),
                Some(used),
                color,
                "2h".to_owned(),
            )
        };
        let spec = WidgetChipSpec::AiOpenCode {
            columns: vec![
                column("5h", 0.82, (229, 89, 89)),
                column("7d", 0.54, (240, 170, 60)),
                column("30d", 0.31, (42, 181, 138)),
            ],
            appearance,
            warning_threshold: 75,
            show_reset: true,
            compact: false,
        };
        check(&spec, 216.0, &format!("OpenCode {appearance:?}"));
    }
    for appearance in [
        SystemStatsAppearance::Columns,
        SystemStatsAppearance::Sparklines,
        SystemStatsAppearance::Rings,
        SystemStatsAppearance::InlineCompact,
        SystemStatsAppearance::StackedBars,
        SystemStatsAppearance::DominantCapsule,
    ] {
        let column = |label, ratio: f32| SystemStatColumn {
            label,
            value_text: format!("{:.0}%", ratio * 100.0),
            ratio,
            bar_color: (92, 142, 255),
            warm_text: ratio > 0.9,
        };
        let spec = WidgetChipSpec::SystemStats {
            columns: vec![
                column("CPU", 0.42),
                column("RAM", 0.78),
                column("GPU", 0.95),
            ],
            appearance,
            alert_colors: true,
            temp_text: Some("88°C".into()),
            temp_alert: 2,
            histories: vec![vec![0.2, 0.7, 0.4]; 3],
        };
        check(&spec, 230.0, &format!("stats {appearance:?}"));
    }
    for appearance in [
        StorageAppearance::DriveBar,
        StorageAppearance::RingGauge,
        StorageAppearance::CompactBadge,
        StorageAppearance::SplitRatio,
        StorageAppearance::MultiStrip,
        StorageAppearance::FillCapsule,
    ] {
        let entry = |letter: &str, used_ratio, focused| StorageChipEntry {
            letter: letter.into(),
            metric_text: "118 GB free".into(),
            compact_text: "118 GB".into(),
            pair_text: "118 / 476 GB".into(),
            used_ratio,
            focused,
        };
        let entries = vec![entry("C:", 0.95, true), entry("D:", 0.4, false)];
        let spec = WidgetChipSpec::Storage {
            drives: vec![("C:".into(), "95%".into())],
            appearance,
            all_entries: entries.clone(),
            entries,
            alert_colors: true,
            show_all_drives: true,
        };
        check(&spec, 200.0, &format!("storage {appearance:?}"));
    }
}

#[test]
fn high_contrast_weather_looks_use_only_the_system_pair() {
    use crate::widgets::WeatherKind;
    use opentaskbar_core::settings::{WeatherAppearance, WeatherDetailMode};
    use opentaskbar_ui::weather_style::{WeatherChipStyleData, WeatherHourlyChipPoint};

    let engine = DcompEngine::for_previews().expect("headless preview");
    for appearance in &WeatherAppearance::ALL[1..] {
        for kind in [WeatherKind::Clear, WeatherKind::Rain] {
            let hour = |hour: &str| WeatherHourlyChipPoint {
                hour: hour.into(),
                temp: "23°".into(),
                kind,
            };
            let spec = WidgetChipSpec::Weather {
                sky_time: crate::dock::dynamic_island::SkyTime::default(),
                available: true,
                icon_only: false,
                icon_color: (250, 190, 60),
                kind,
                temp: "22°C".into(),
                place: "Istanbul".into(),
                condition: "Clear".into(),
                today_range: Some("24° / 14°".into()),
                style: Some(Box::new(WeatherChipStyleData {
                    appearance: *appearance,
                    detail: WeatherDetailMode::PrecipWind,
                    temp_short: "22°".into(),
                    feels_like: Some("21°".into()),
                    lo_label: Some("14°".into()),
                    hi_label: Some("24°".into()),
                    range_permille: Some(700),
                    humidity: Some("48%".into()),
                    wind: Some("9 mph".into()),
                    precip_prob: Some(40),
                    hourly: vec![hour("15"), hour("16"), hour("17")],
                    mini: false,
                })),
            };
            let width = engine.dock_weather_width(&spec, 196.0);
            let image = render_sized_with_system_colors(
                &engine,
                &spec,
                width,
                &ChipPaintData::Live,
                true,
                TEST_CONTRAST_PAIR,
            );
            assert_image_only_system_pair(&image, &format!("weather {appearance:?} {kind:?}"));
        }
    }
}

#[test]
fn high_contrast_media_styles_use_only_the_system_pair() {
    use crate::widgets::MediaChipHint;
    use opentaskbar_core::settings::{MediaChipStyle, MediaTitleWidth};

    let engine = DcompEngine::for_previews().expect("headless preview");
    let spec = WidgetChipSpec::Media {
        title: "Midnight City".into(),
        artist: "M83".into(),
        position_text: "1:12".into(),
        duration_text: "4:03".into(),
        progress: 0.3,
    };
    for style in &MediaChipStyle::ALL[1..] {
        for playing in [false, true] {
            let title_width = MediaTitleWidth::default();
            let hint = MediaChipHint {
                playing,
                progress: 0.3,
                has_media: true,
                style: *style,
                title_width,
                adaptive_bg_enabled: true,
                ambient_accent: Some((220, 60, 140)),
                color_intensity: 80,
                ..MediaChipHint::default()
            };
            let width =
                opentaskbar_ui::media_style::media_chip_width_dips(*style, title_width, true);
            let image = render_sized_with_system_colors(
                &engine,
                &spec,
                width,
                &ChipPaintData::Media(hint),
                true,
                TEST_CONTRAST_PAIR,
            );
            assert_image_only_system_pair(&image, &format!("media {style:?} playing={playing}"));
        }
    }
}

/// The cover of an arranged chip follows the system pair like the original one, and it is
/// painted in the zone that switches the session.
#[test]
fn high_contrast_arranged_media_uses_only_the_system_pair() {
    use crate::widgets::MediaChipHint;
    use opentaskbar_core::settings::{ChipLook, ChipPart};
    use opentaskbar_ui::chip_look::{
        ChipLookData, ComposedChip, ComposedControls, ComposedMetric, MediaContent,
        composed_media_zones,
    };

    let engine = DcompEngine::for_previews().expect("headless preview");
    let (width, height) = (300.0, 40.0);
    let parts = [
        ChipPart::Value,
        ChipPart::Icon,
        ChipPart::Graph,
        ChipPart::Text,
    ];
    let content = MediaContent {
        has_media: true,
        has_artist: true,
        has_timeline: true,
    };
    let zones = composed_media_zones(&parts, content, width, height);
    for playing in [false, true] {
        let hint = MediaChipHint {
            playing,
            progress: 0.3,
            has_media: true,
            adaptive_bg_enabled: true,
            ambient_accent: Some((220, 60, 140)),
            color_intensity: 80,
            ..MediaChipHint::default()
        };
        let spec = WidgetChipSpec::Styled {
            base: Box::new(WidgetChipSpec::Media {
                title: "Midnight City".into(),
                artist: "M83".into(),
                position_text: "1:12".into(),
                duration_text: "4:03".into(),
                progress: 0.3,
            }),
            look: ChipLook::Original,
            data: ChipLookData::Composed(ComposedChip {
                parts: parts.to_vec(),
                icon: None,
                metrics: vec![ComposedMetric {
                    text: "M83".into(),
                    value: "Midnight City".into(),
                    share: Some(300),
                    trend: Vec::new(),
                }],
                details: Vec::new(),
                controls: ComposedControls::Transport {
                    has_media: true,
                    playing,
                },
            }),
        };
        let image = render_sized_with_system_colors(
            &engine,
            &spec,
            width,
            &ChipPaintData::Media(hint),
            true,
            TEST_CONTRAST_PAIR,
        );
        assert_image_only_system_pair(&image, &format!("arranged media playing={playing}"));

        let scale = image.width() as f32 / width;
        let marked = |(left, right): (f32, f32)| {
            let columns = (left * scale) as u32..(right * scale) as u32;
            columns
                .flat_map(|x| (8..image.height() - 8).map(move |y| (x, y)))
                .filter(|&(x, y)| image.get_pixel(x, y).0[2] > 200)
                .count()
        };
        for zone in [zones.cover, zones.title, zones.timeline, zones.artist] {
            let zone = zone.expect("every part has room");
            assert!(marked(zone) > 10, "nothing is painted in {zone:?}");
        }
    }
}

#[cfg(test)]
fn render_vertical_cell(engine: &DcompEngine, id: &str, spec: &WidgetChipSpec) -> image::RgbaImage {
    engine
        .paint_vertical_widget_chip_surface(
            id,
            spec,
            &opentaskbar_core::settings::DockSettings::default(),
            56.0,
            60.0,
            2.0,
            true,
            WidgetInteraction::Idle,
            None,
            1.0,
            ChipChrome::FrostedPill,
            |engine, width, height, paint| {
                engine.preview_pixels(width, height, &mut |dc| paint(dc))
            },
        )
        .expect("vertical cell render")
}

#[cfg(test)]
fn vertical_test_stock(freshness: &str) -> WidgetChipSpec {
    WidgetChipSpec::StockMarket {
        icon: WidgetIcon::Glyph(0xE9D9),
        symbol: "AAPL".into(),
        price: Some("425".into()),
        change: Some("+1.2%".into()),
        change_positive: true,
        freshness: Some(freshness.into()),
        stale: false,
        status: "Unavailable".into(),
    }
}

#[cfg(test)]
fn styled_for_test(base: WidgetChipSpec) -> WidgetChipSpec {
    WidgetChipSpec::Styled {
        base: Box::new(base),
        look: opentaskbar_core::settings::ChipLook::Minimal,
        data: opentaskbar_ui::chip_look::ChipLookData::Custom {
            label: String::new(),
            value: "425".into(),
            share: None,
            icon: WidgetIcon::Glyph(0xE81E),
            tone: opentaskbar_ui::chip_marks::MarkTone::Accent,
        },
    }
}

#[cfg(test)]
fn live_channel_for_test() -> WidgetChipSpec {
    WidgetChipSpec::Social {
        widget_id: "social_youtube",
        brand_color: (255, 0, 0),
        label: "Channel".into(),
        value_text: "48K".into(),
        configured: true,
        playback: None,
        ambient: Some(opentaskbar_ui::chip_spec::LiveAmbient {
            palette: crate::widgets::media_ambient::AmbientPalette {
                colors: [(200, 40, 40), (60, 20, 90), (20, 30, 60)],
                accent: (200, 40, 40),
                is_monochrome: false,
            },
            playing: true,
        }),
    }
}

#[test]
fn high_contrast_vertical_cells_use_only_the_system_pair() {
    let engine = DcompEngine::for_previews().expect("headless preview");
    let _colors = TestSystemColors::set(Some(TEST_CONTRAST_PAIR));
    let progress = WidgetChipSpec::SystemStats {
        columns: vec![opentaskbar_ui::chip_spec::SystemStatColumn {
            label: "CPU",
            value_text: "42%".into(),
            ratio: 0.42,
            bar_color: (92, 142, 255),
            warm_text: false,
        }],
        appearance: opentaskbar_core::settings::SystemStatsAppearance::Original,
        alert_colors: true,
        temp_text: None,
        temp_alert: 0,
        histories: Vec::new(),
    };
    for (id, spec) in [
        ("stockmarket", vertical_test_stock("2m")),
        ("stats", progress),
        ("social_youtube", styled_for_test(live_channel_for_test())),
    ] {
        let image = render_vertical_cell(&engine, id, &spec);
        assert_image_only_system_pair(&image, &format!("vertical {id}"));
    }
}

#[test]
fn vertical_surface_key_follows_what_the_cell_paints() {
    let key = |id: &str, spec: &WidgetChipSpec| {
        let mut out = String::new();
        write_vertical_surface_key(
            &mut out,
            id,
            spec,
            (56.0, 60.0),
            true,
            (None, 1.0),
            WidgetInteraction::Idle,
            ChipChrome::FrostedPill,
        );
        out
    };
    // The look hides the age of the quote, the vertical cell shows it.
    let stock = |freshness: &str| styled_for_test(vertical_test_stock(freshness));
    assert_ne!(
        key("stockmarket", &stock("1m")),
        key("stockmarket", &stock("2m"))
    );
    assert_eq!(
        key("stockmarket", &stock("1m")),
        key("stockmarket", &vertical_test_stock("1m"))
    );

    let ai = |used: f32, reset: &str| WidgetChipSpec::AiStyled {
        base: Box::new(WidgetChipSpec::AiDual {
            provider_id: "aiusage_claude",
            brand_color: Some((217, 119, 87)),
            rows: vec![("5h".into(), Some(used), (42, 181, 138), reset.into())],
            session_row: 0,
            percent: opentaskbar_widgets::telemetry::AiPercentMode::Off,
        }),
        appearance: opentaskbar_core::settings::AiWidgetFamily::for_widget("aiusage_claude")
            .expect("styled provider")
            .appearances()[1],
        show_reset: false,
    };
    // The cell shows the reset time even while the look hides it.
    assert_ne!(
        key("aiusage_claude", &ai(0.4, "2h")),
        key("aiusage_claude", &ai(0.4, "1h"))
    );

    let contrast = {
        let _colors = TestSystemColors::set(Some(TEST_CONTRAST_PAIR));
        key("stockmarket", &stock("1m"))
    };
    assert_ne!(contrast, key("stockmarket", &stock("1m")));
}

#[test]
fn vertical_live_cells_keep_their_ambience_under_a_dock_look() {
    let styled = styled_for_test(live_channel_for_test());
    assert!(styled.dock_live_ambient(true).is_some());
    assert!(styled.dock_live_ambient(false).is_none());
    let engine = DcompEngine::for_previews().expect("headless preview");
    let plain = render_vertical_cell(&engine, "social_youtube", &live_channel_for_test());
    let look = render_vertical_cell(&engine, "social_youtube", &styled);
    assert!(plain == look, "a dock look changed the vertical live cell");
}

#[test]
fn vertical_lucide_icons_paint_inside_their_slot() {
    let engine = DcompEngine::for_previews().expect("headless preview");
    let spec = WidgetChipSpec::Timed {
        is_focus: false,
        running: false,
        text: String::new(),
    };
    for id in [
        "quicknotes",
        "todo",
        "filedrop",
        "clipboardhistory",
        "currency",
        "crypto",
        "stockmarket",
        "githubactivity",
        "gitstatus",
        "email",
    ] {
        assert!(vertical_widget_icon(id).is_some(), "{id}");
        let image = render_vertical_cell(&engine, id, &spec);
        let scale = 2.0;
        let (cx, cy) = (
            (28.0 + VERTICAL_WIDGET_ICON_CENTER_X_OFFSET_DIPS) * scale,
            VERTICAL_WIDGET_ICON_CENTER_Y_DIPS * scale,
        );
        // The slot is 18 DIP wide for a 15 DIP icon.
        let lit: Vec<_> = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| (12..108).contains(x) && *y > 6 && pixel.0[1] > 150)
            .map(|(x, y, _)| (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy))
            .collect();
        assert!(lit.len() > 30, "{id} painted {} icon pixels", lit.len());
        assert!(
            lit.iter()
                .all(|(dx, dy)| dx.abs() <= 10.0 * scale && dy.abs() <= 10.0 * scale),
            "{id} leaves its icon slot"
        );
    }
}

#[test]
fn island_clock_ignores_the_dock_appearance() {
    use opentaskbar_core::settings::{ClockAppearance, ClockDateLayout};

    let engine = DcompEngine::for_previews().expect("headless preview");
    for layout in [ClockDateLayout::Beside, ClockDateLayout::Below] {
        let spec = |appearance| WidgetChipSpec::Clock {
            layout,
            appearance,
            sky_time: crate::dock::dynamic_island::SkyTime::default(),
            time: "14:32".into(),
            date: "24 Dec".into(),
            weekday: "Thu".into(),
            hour: 14,
            minute: 32,
            second: None,
            day: 24,
            month_short: "Dec".into(),
            weekday_full: "Thursday".into(),
            year: 2026,
            tz_label: "UTC".into(),
            numeric_date: false,
            font: None,
        };
        let page = |appearance| {
            let spec = spec(appearance);
            let width = engine
                .compact_island_chip_width(&spec)
                .expect("clock width");
            let image = engine
                .paint_widget_chip_surface(
                    &spec,
                    width,
                    38.0,
                    2.0,
                    true,
                    WidgetInteraction::Idle,
                    None,
                    1.0,
                    ChipChrome::Bare,
                    &ChipPaintData::Live,
                    |engine, width, height, paint| {
                        engine.preview_pixels(width, height, &mut |dc| paint(dc))
                    },
                )
                .expect("island clock render");
            (width, image)
        };
        let original = page(ClockAppearance::Original);
        for appearance in [
            ClockAppearance::CalendarLeaf,
            ClockAppearance::AnalogDial,
            ClockAppearance::DayProgress,
            ClockAppearance::TimezoneCapsule,
        ] {
            assert!(page(appearance) == original, "{appearance:?} {layout:?}");
        }
    }
}

#[test]
fn high_contrast_calendar_leaf_keeps_its_month_readable() {
    let engine = DcompEngine::for_previews().expect("headless preview");
    let spec = |month: &str| WidgetChipSpec::Clock {
        layout: opentaskbar_core::settings::ClockDateLayout::default(),
        appearance: opentaskbar_core::settings::ClockAppearance::CalendarLeaf,
        sky_time: crate::dock::dynamic_island::SkyTime::default(),
        time: "14:32".into(),
        date: "24 Dec".into(),
        weekday: "Thu".into(),
        hour: 14,
        minute: 32,
        second: None,
        day: 24,
        month_short: month.into(),
        weekday_full: "Thursday".into(),
        year: 2026,
        tz_label: "UTC".into(),
        numeric_date: false,
        font: None,
    };
    let (white, black) = ((255, 255, 255), (0, 0, 0));
    for (dark, pair) in [(true, (white, black)), (false, (black, white))] {
        let with = render_with_system_colors(&engine, &spec("Dec"), dark, pair);
        let without = render_with_system_colors(&engine, &spec(""), dark, pair);
        let contrast = with
            .pixels()
            .zip(without.pixels())
            .map(|(a, b)| a.0[1].abs_diff(b.0[1]))
            .max()
            .unwrap_or_default();
        assert!(contrast > 120, "dark={dark}: month contrast is {contrast}");
    }
}

/// Median cost of one dock pass over every built-in chip: measuring looks whose texts are
/// cached, and drawing each chip into an offscreen Direct2D target.
#[test]
#[ignore = "manual width and drawing benchmark"]
fn chip_look_width_and_paint_cost() {
    use opentaskbar_core::settings::{ChipLook, ChipLookFamily, DockSettings};
    use std::time::{Duration, Instant};

    fn median(rounds: usize, mut pass: impl FnMut()) -> (Duration, Duration, Duration) {
        for _ in 0..3 {
            pass();
        }
        let mut times: Vec<_> = (0..rounds)
            .map(|_| {
                let start = Instant::now();
                pass();
                start.elapsed()
            })
            .collect();
        times.sort_unstable();
        (times[rounds / 2], times[0], times[rounds - 1])
    }

    let engine = DcompEngine::for_previews().expect("headless preview");
    let runtime = crate::widgets::WidgetRuntime::default();
    let ids: Vec<&str> = crate::widgets::registry::BUILTINS
        .iter()
        .filter(|widget| widget.catalog)
        .map(|widget| widget.id.as_ref())
        .collect();
    let mut mixed = DockSettings::default();
    mixed.set_chip_look("battery", ChipLook::Ring);
    let mut selected = DockSettings::default();
    for id in &ids {
        if let Some(family) = ChipLookFamily::for_widget(id) {
            selected.set_chip_look(id, family.looks()[1]);
        }
    }
    for (name, settings) in [
        ("default", DockSettings::default()),
        ("mixed", mixed),
        ("selected", selected),
    ] {
        let specs: Vec<_> = ids
            .iter()
            .map(|id| runtime.chip_spec(id, &settings, true))
            .collect();
        let width = median(101, || {
            for spec in &specs {
                std::hint::black_box(engine.dock_count_chip_width(spec));
            }
        });
        let paint = median(21, || {
            for spec in &specs {
                engine
                    .paint_widget_chip_surface(
                        spec,
                        engine.dock_count_chip_width(spec).unwrap_or(140.0),
                        40.0,
                        1.0,
                        true,
                        WidgetInteraction::Idle,
                        None,
                        1.0,
                        ChipChrome::FrostedPill,
                        &ChipPaintData::Live,
                        |engine, width, height, paint| {
                            engine.preview_pixels(width, height, &mut |dc| paint(dc))
                        },
                    )
                    .expect("render chip");
            }
        });
        eprintln!("{name}: width {width:?}, offscreen paint {paint:?} (median, min, max)");
    }
}

/// A squeezed chip asks for sizes a fraction of a point apart. Sharing one format between
/// them cut the end off texts that were measured to fit.
#[test]
fn a_text_never_borrows_a_format_of_another_size() {
    let engine = DcompEngine::for_previews().expect("headless preview");
    for size in [9.99, 9.5, 9.74, 9.62, 12.0, 11.51, 11.88] {
        let format = engine
            .cached_text_format(size, true, 1)
            .expect("text format");
        // SAFETY: `format` is a live DirectWrite object owned by this test.
        let given = unsafe { format.GetFontSize() };
        assert!((given - size).abs() <= 1.0 / 32.0, "{given} for {size}");
    }
}

#[test]
fn chip_looks_render_for_every_widget_in_both_themes_and_high_contrast() {
    use crate::widgets::IslandDevIcon;
    use opentaskbar_core::settings::ChipLookFamily as Family;
    use opentaskbar_ui::chip_look::{
        ChipLookData, ItemKind, ItemState, QuoteMove, TimerKind, TimerState, trend_points,
    };
    use opentaskbar_ui::chip_marks::MarkTone;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let dump = std::env::var_os("OPENTASKBAR_DUMP_CHIP_LOOKS").map(std::path::PathBuf::from);
    if let Some(dir) = &dump {
        std::fs::create_dir_all(dir).expect("create preview directory");
    }
    let timer = |kind, state, time: &str, share: Option<u16>, label: &str| ChipLookData::Timer {
        kind,
        state,
        time: time.into(),
        total: share.map(|_| "25:00".into()),
        share: share.or((kind == TimerKind::Stopwatch).then_some(307)),
        label: label.into(),
        laps: if kind == TimerKind::Stopwatch {
            "Laps: 3".into()
        } else {
            String::new()
        },
        sessions: (kind == TimerKind::Focus).then_some((2, 4)),
    };
    let quote = |symbol: &str, price: Option<&str>, change: Option<(&str, f64)>, stale| {
        ChipLookData::Quote {
            glyph: '\u{E945}',
            symbol: symbol.into(),
            price: price.map(Into::into),
            change: change.map(|(text, _)| text.into()),
            movement: QuoteMove::from_percent(change.map(|(_, percent)| percent)),
            trend: price.map_or_else(Vec::new, |_| {
                trend_points([4.0, 5.0, 4.5, 6.0, 5.5, 5.0, 7.0, 6.0, 8.0])
            }),
            stale,
            status: "Loading rates".into(),
        }
    };
    let control = |base| {
        let mut data = crate::widgets::control_look_data(&base).expect("look data");
        if let ChipLookData::Awake {
            active: true,
            until,
            ..
        } = &mut data
        {
            *until = Some("17:30".into());
        }
        data
    };
    let pulls = |pulls: &str, issues: Option<&str>, total: Option<&str>| ChipLookData::Pulls {
        title: "opentaskbar".into(),
        pulls: Some(pulls.into()),
        issues: issues.map(Into::into),
        total: total.map(Into::into),
        share: total.filter(|total| *total != "0").map(|_| 364),
        stale: issues.is_none(),
    };
    let contributions = |count: &str, days| ChipLookData::Contributions {
        icon: IslandDevIcon::GitHub,
        count: count.into(),
        label: "Today".into(),
        active: count != "0",
        streak: "14d".into(),
        days,
        stale: false,
    };
    let stars = |growth: &str, stale| ChipLookData::Stars {
        stars: "18.4K".into(),
        growth: growth.into(),
        growing: growth != "0",
        period: "Last 30 days".into(),
        trend: if growth == "0" {
            Vec::new()
        } else {
            trend_points([0.0, 8.0, 21.0, 34.0, 61.0, 88.0, 97.0, 142.0])
        },
        goal: ("20K".into(), 920),
        stale,
    };
    let repo = |branch: &str, sync: Option<&str>, clean: bool| ChipLookData::Repo {
        name: "opentaskbar".into(),
        branch: Some(branch.into()),
        sync: sync.map(Into::into),
        changes: Some(if clean { "Clean" } else { "3 changed" }.into()),
        clean: Some(clean),
        commit: Some("0496ac2".into()),
        tone: if clean {
            MarkTone::Good
        } else {
            MarkTone::Accent
        },
        stale: false,
    };
    let service = |icon, value: &str, badge: Option<&str>, attention, fill| ChipLookData::Service {
        icon,
        value: value.into(),
        caption: "Last 7 days".into(),
        badge: badge.map(Into::into),
        lines: [value.into(), "Delivered · 99%".into()],
        tone: if attention {
            MarkTone::Warn
        } else {
            MarkTone::Good
        },
        attention,
        fill,
        stale: badge.is_none(),
    };
    let traffic = |icon, count: &str, percent: Option<f64>, days: &[f64]| ChipLookData::Traffic {
        icon,
        name: "Plausible".into(),
        period: "14 days".into(),
        count: count.into(),
        change: percent.map(|percent| format!("{percent:+.0}%")),
        movement: QuoteMove::from_percent(percent),
        trend: trend_points(days.iter().copied()),
        periods: percent.map(|percent| {
            if percent > 0.0 {
                (1000, 862)
            } else {
                (940, 1000)
            }
        }),
        active: count != "0",
        stale: false,
    };
    let stream = |icon, name: &str, live: u16, viewers: Option<&str>| ChipLookData::Stream {
        icon,
        name: name.into(),
        status: match live {
            0 => "Offline".into(),
            1 => "Live".into(),
            live => format!("{live} Live Now"),
        },
        live: live > 0,
        count: live.to_string(),
        viewers: viewers.map(Into::into),
        stale: false,
    };
    let audience = |icon, count: &str, following: Option<&str>| ChipLookData::Audience {
        icon,
        name: "@arda.dev".into(),
        count: count.into(),
        label: "Followers".into(),
        following: following.map(|count| (count.into(), "Following".into())),
        goal: (count != "–").then(|| ("200K".into(), 672)),
        stale: false,
    };
    let items =
        |kind, state, glyph, title: &str, count: Option<&str>, summary: &str| ChipLookData::Items {
            kind,
            state,
            glyph,
            title: title.into(),
            count: count.map(Into::into),
            summary: summary.into(),
            tags: if kind == ItemKind::Files && count.is_some_and(|count| count != "0") {
                ["PDF", "PNG", "ZIP"].map(Into::into).into()
            } else {
                Vec::new()
            },
            done: (kind == ItemKind::Tasks && state == ItemState::Filled)
                .then(|| ("2/5".into(), 400)),
        };
    let custom = |value: &str, share, icon| ChipLookData::Custom {
        label: "Disk usage".into(),
        value: value.into(),
        share,
        icon,
        tone: MarkTone::Accent,
    };
    let samples = [
        (
            "month",
            Family::Progress,
            ChipLookData::Period {
                percent: "71%".into(),
                unit: "month".into(),
                left: "9d left".into(),
                share: 710,
            },
        ),
        (
            "city",
            Family::WorldClock,
            ChipLookData::City {
                code: "TYO".into(),
                city: "Tokyo".into(),
                time: "14:25".into(),
                utc: "UTC+9".into(),
                night: false,
                minute: Some(865),
            },
        ),
        (
            "prayer",
            Family::Prayer,
            ChipLookData::Prayer {
                name: "Asr".into(),
                time: "16:12".into(),
                countdown: "in 78 min".into(),
                city: "Ankara".into(),
                share: Some(540),
                soon: false,
            },
        ),
        (
            "prayer-notice",
            Family::Prayer,
            ChipLookData::Notice("Choose a city".into()),
        ),
        (
            "stopwatch",
            Family::Stopwatch,
            timer(
                TimerKind::Stopwatch,
                TimerState::Running,
                "04:18.42",
                None,
                "Running",
            ),
        ),
        (
            "countdown",
            Family::Countdown,
            timer(
                TimerKind::Countdown,
                TimerState::Running,
                "12:40",
                Some(507),
                "Running",
            ),
        ),
        (
            "countdown-unset",
            Family::Countdown,
            timer(
                TimerKind::Countdown,
                TimerState::Ready,
                "00:00",
                None,
                "Ready",
            ),
        ),
        (
            "focus",
            Family::Focus,
            timer(
                TimerKind::Focus,
                TimerState::Running,
                "18:45",
                Some(750),
                "Focus",
            ),
        ),
        (
            "battery",
            Family::Battery,
            control(WidgetChipSpec::BatteryLiquid {
                present: true,
                percent: 78,
                charging: false,
                wave_phase: 0.0,
            }),
        ),
        (
            "battery-charging",
            Family::Battery,
            control(WidgetChipSpec::BatteryLiquid {
                present: true,
                percent: 64,
                charging: true,
                wave_phase: 0.0,
            }),
        ),
        (
            "battery-low",
            Family::Battery,
            control(WidgetChipSpec::BatteryLiquid {
                present: true,
                percent: 14,
                charging: false,
                wave_phase: 0.0,
            }),
        ),
        (
            "battery-none",
            Family::Battery,
            control(WidgetChipSpec::BatteryLiquid {
                present: false,
                percent: 0,
                charging: false,
                wave_phase: 0.0,
            }),
        ),
        (
            "audio",
            Family::Audio,
            control(WidgetChipSpec::Audio {
                volume: 68,
                muted: false,
            }),
        ),
        (
            "audio-muted",
            Family::Audio,
            control(WidgetChipSpec::Audio {
                volume: 68,
                muted: true,
            }),
        ),
        (
            "brightness",
            Family::Brightness,
            control(WidgetChipSpec::Brightness {
                percent: Some(75),
                monitor_count: 2,
                linked: true,
                show_percent: true,
            }),
        ),
        (
            "quicksettings",
            Family::QuickSettings,
            control(WidgetChipSpec::QuickSettings {
                pills: [true, false, true].map(|on| (String::new(), on)),
                order: opentaskbar_core::settings::QuickSettingsGroup::ALL,
            }),
        ),
        (
            "keyboard",
            Family::Keyboard,
            control(WidgetChipSpec::Keyboard {
                code: "TRQ".into(),
                display_name: "Türkçe Q".into(),
            }),
        ),
        (
            "awake",
            Family::Awake,
            control(WidgetChipSpec::Awake {
                mood: crate::widgets::CaffeineMood::ActiveTimed,
                label: "Awake",
                remaining: Some("1h 30m".into()),
                keep_display: true,
            }),
        ),
        (
            "awake-off",
            Family::Awake,
            control(WidgetChipSpec::Awake {
                mood: crate::widgets::CaffeineMood::Off,
                label: "Awake",
                remaining: None,
                keep_display: false,
            }),
        ),
        (
            "screenshot",
            Family::Screenshot,
            control(WidgetChipSpec::Screenshot {
                region_label: "Region",
                window_label: "Window",
                fullscreen_label: "Full screen",
            }),
        ),
        (
            "quote-up",
            Family::Quote,
            quote("BTC", Some("$96,420"), Some(("+2.84%", 2.84)), false),
        ),
        (
            "quote-down",
            Family::Quote,
            quote("EUR/TRY", Some("37.1842"), Some(("−0.24%", -0.24)), false),
        ),
        (
            "quote-flat",
            Family::Quote,
            quote("USD/TRY", Some("35.42"), Some(("0.00%", 0.0)), false),
        ),
        (
            "quote-unknown",
            Family::Quote,
            quote("PEPE", Some("$0.00001234"), None, false),
        ),
        (
            "quote-stale",
            Family::Quote,
            quote("NVDA", Some("$138.60"), Some(("+3.15%", 3.15)), true),
        ),
        (
            "quote-loading",
            Family::Quote,
            quote("USD/TRY", None, None, false),
        ),
        ("pulls", Family::Pulls, pulls("4", Some("7"), Some("11"))),
        (
            "pulls-none",
            Family::Pulls,
            pulls("0", Some("0"), Some("0")),
        ),
        ("pulls-unknown", Family::Pulls, pulls("4", None, None)),
        (
            "contributions",
            Family::Contributions,
            contributions("6", [1, 3, 2, 4, 3, 2, 4, 0, 2, 4]),
        ),
        (
            "contributions-none",
            Family::Contributions,
            contributions("0", [0; 10]),
        ),
        ("stars", Family::Stars, stars("+142", false)),
        ("stars-still", Family::Stars, stars("0", true)),
        ("repo", Family::Repo, repo("main", Some("↑2"), false)),
        ("repo-clean", Family::Repo, repo("main", None, true)),
        (
            "repo-long",
            Family::Repo,
            repo("feature/a-very-long-branch-name", Some("↑1 ↓4"), false),
        ),
        (
            "repo-waiting",
            Family::Repo,
            ChipLookData::Waiting {
                icon: IslandDevIcon::GitBranch,
                placeholder: "–".into(),
                status: "Choose a repository".into(),
            },
        ),
        (
            "delivery",
            Family::Delivery,
            service(IslandDevIcon::Resend, "124", Some("99%"), true, Some(992)),
        ),
        (
            "delivery-none",
            Family::Delivery,
            service(IslandDevIcon::Resend, "0", None, false, None),
        ),
        (
            "issues",
            Family::Issues,
            service(
                IslandDevIcon::Linear,
                "25",
                Some("In progress · 18"),
                true,
                Some(720),
            ),
        ),
        (
            "project",
            Family::Project,
            service(
                IslandDevIcon::Supabase,
                "41.8K",
                Some("Healthy"),
                false,
                Some(1000),
            ),
        ),
        (
            "solved",
            Family::Solved,
            ChipLookData::Contributions {
                icon: IslandDevIcon::LeetCode,
                count: "412".into(),
                label: "LeetCode".into(),
                active: true,
                streak: "14d".into(),
                days: [1, 2, 4, 3, 1, 2, 3, 4, 2, 3],
                stale: false,
            },
        ),
        (
            "traffic",
            Family::Traffic,
            traffic(IslandDevIcon::Plausible, "8.2K", Some(16.0), &[]),
        ),
        (
            "traffic-none",
            Family::Traffic,
            traffic(IslandDevIcon::Plausible, "0", None, &[]),
        ),
        (
            "daily-traffic",
            Family::DailyTraffic,
            traffic(
                IslandDevIcon::DataFast,
                "4.0K",
                Some(-6.0),
                &[9.0, 7.0, 8.0, 6.0, 6.5, 4.0],
            ),
        ),
        (
            "daily-traffic-short",
            Family::DailyTraffic,
            traffic(IslandDevIcon::Dub, "3.9K", Some(9.0), &[5.0]),
        ),
        (
            "stream-live",
            Family::Stream,
            stream(IslandDevIcon::Twitch, "denizplays", 1, Some("2.4K")),
        ),
        (
            "stream-many",
            Family::Stream,
            stream(IslandDevIcon::Kick, "Kick", 3, None),
        ),
        (
            "stream-offline",
            Family::Stream,
            stream(IslandDevIcon::Twitch, "denizplays", 0, None),
        ),
        (
            "stream-missing",
            Family::Stream,
            ChipLookData::Waiting {
                icon: IslandDevIcon::Kick,
                placeholder: "–".into(),
                status: "Add channels in Settings".into(),
            },
        ),
        (
            "audience-video",
            Family::Audience,
            audience(IslandDevIcon::YouTube, "134.5K", None),
        ),
        (
            "audience",
            Family::Audience,
            audience(IslandDevIcon::Kick, "12.7K", None),
        ),
        (
            "audience-pair",
            Family::AudiencePair,
            audience(IslandDevIcon::Instagram, "18.9K", Some("312")),
        ),
        (
            "audience-pair-zero",
            Family::AudiencePair,
            audience(IslandDevIcon::X, "0", Some("–")),
        ),
        (
            "notes",
            Family::Notes,
            items(
                ItemKind::Notes,
                ItemState::Filled,
                '\u{E70B}',
                "Weekly plan",
                Some("6"),
                "6 notes",
            ),
        ),
        (
            "notes-none",
            Family::Notes,
            items(
                ItemKind::Notes,
                ItemState::Empty,
                '\u{E70B}',
                "Quick Notes",
                Some("0"),
                "No notes yet",
            ),
        ),
        (
            "tasks",
            Family::Tasks,
            items(
                ItemKind::Tasks,
                ItemState::Filled,
                '\u{E9D5}',
                "Review report",
                Some("3"),
                "3 left",
            ),
        ),
        (
            "tasks-done",
            Family::Tasks,
            items(
                ItemKind::Tasks,
                ItemState::Empty,
                '\u{E8FB}',
                "Todo",
                Some("0"),
                "All Clear",
            ),
        ),
        (
            "files",
            Family::Files,
            items(
                ItemKind::Files,
                ItemState::Filled,
                '\u{E8B7}',
                "3 items",
                Some("3"),
                "PDF · PNG · ZIP",
            ),
        ),
        (
            "files-none",
            Family::Files,
            items(
                ItemKind::Files,
                ItemState::Empty,
                '\u{E8B7}',
                "File Drop",
                Some("0"),
                "Shelf is empty",
            ),
        ),
        (
            "clips",
            Family::Clips,
            items(
                ItemKind::Clips,
                ItemState::Filled,
                '\u{E8C8}',
                "Link",
                Some("12"),
                "12 clips",
            ),
        ),
        (
            "clips-paused",
            Family::Clips,
            items(
                ItemKind::Clips,
                ItemState::Blocked,
                '\u{E769}',
                "Clipboard history",
                None,
                "Paused",
            ),
        ),
        (
            "clips-none",
            Family::Clips,
            items(
                ItemKind::Clips,
                ItemState::Empty,
                '\u{E8C8}',
                "Clipboard history",
                Some("0"),
                "No History",
            ),
        ),
        (
            "mail",
            Family::Mail,
            items(
                ItemKind::Mail,
                ItemState::Filled,
                '\u{E715}',
                "Outlook",
                Some("5"),
                "Unread: 5",
            ),
        ),
        (
            "mail-zero",
            Family::Mail,
            items(
                ItemKind::Mail,
                ItemState::Empty,
                '\u{E715}',
                "Outlook",
                Some("0"),
                "Unread: 0",
            ),
        ),
        (
            "mail-unknown",
            Family::Mail,
            items(
                ItemKind::Mail,
                ItemState::Unknown,
                '\u{E783}',
                "Outlook",
                None,
                "Unavailable",
            ),
        ),
        (
            "mail-signed-out",
            Family::Mail,
            items(
                ItemKind::Mail,
                ItemState::Blocked,
                '\u{E715}',
                "Email",
                None,
                "Sign in required",
            ),
        ),
        (
            "custom",
            Family::Custom,
            custom("72%", Some(720), WidgetIcon::Glyph(0xE81E)),
        ),
        (
            "custom-zero",
            Family::Custom,
            custom("0", Some(0), WidgetIcon::Glyph(0xE81E)),
        ),
        (
            "custom-plain",
            Family::Custom,
            custom("1.24", None, WidgetIcon::Glyph(0xE81E)),
        ),
        (
            "custom-lucide",
            Family::Custom,
            custom(
                "3",
                None,
                WidgetIcon::Lucide {
                    name: "IconBell",
                    scale: LucideScale::Native,
                    style: LucideStyle::Outline,
                },
            ),
        ),
        (
            "custom-unknown-icon",
            Family::Custom,
            custom(
                "3",
                None,
                WidgetIcon::Lucide {
                    name: "IconMissing",
                    scale: LucideScale::Native,
                    style: LucideStyle::Outline,
                },
            ),
        ),
        (
            "custom-empty",
            Family::Custom,
            custom(
                "",
                None,
                WidgetIcon::PathData("M2 2L22 2L22 22L2 22Z".into()),
            ),
        ),
    ];
    let system = ((255, 255, 0), (0, 0, 128));
    for (theme, dark, pair) in [
        ("dark", true, None),
        ("light", false, None),
        ("contrast", true, Some(system)),
    ] {
        let _colors = TestSystemColors::set(pair);
        for (name, family, data) in &samples {
            for &look in &family.looks()[1..] {
                let spec = WidgetChipSpec::Styled {
                    base: Box::new(WidgetChipSpec::Timed {
                        is_focus: false,
                        running: false,
                        text: String::new(),
                    }),
                    look,
                    data: data.clone(),
                };
                let natural = engine.dock_count_chip_width(&spec).expect("content sized");
                assert!(
                    natural > 40.0 && natural < 260.0,
                    "{name} {look:?}: {natural}"
                );
                for (tier, width, height) in [
                    ("full", natural, 40.0),
                    ("narrow", (natural * 0.8).floor(), 40.0),
                    ("short", natural, 28.0),
                ] {
                    let mut image = engine
                        .paint_widget_chip_surface(
                            &spec,
                            width,
                            height,
                            2.0,
                            dark,
                            WidgetInteraction::Idle,
                            None,
                            1.0,
                            ChipChrome::FrostedPill,
                            &ChipPaintData::Live,
                            |engine, width, height, paint| {
                                engine.preview_pixels(width, height, &mut |dc| paint(dc))
                            },
                        )
                        .expect("render chip look");
                    let context = format!("{theme} {name} {look:?} {tier}");
                    let (w, h) = image.dimensions();
                    use opentaskbar_core::settings::ChipLook;
                    // Icons take the colour of their state instead of the primary ink.
                    let icons_only =
                        matches!(look, ChipLook::Icon | ChipLook::Joined | ChipLook::Active)
                            || (look, *family) == (ChipLook::Stripe, Family::Mail);
                    if icons_only {
                        let card = image.get_pixel(w / 2, 6).0;
                        let (from, to) = if look == ChipLook::Icon {
                            (w / 2 - 14, w / 2 + 14)
                        } else {
                            (h / 2, w - h / 2)
                        };
                        let drawn = image
                            .enumerate_pixels()
                            .filter(|(x, y, _)| (from..to).contains(x) && (12..h - 12).contains(y))
                            .filter(|(_, _, pixel)| {
                                (0..3).any(|c| pixel.0[c].abs_diff(card[c]) > 60)
                            })
                            .count();
                        assert!(drawn > 40, "{context} painted no icon: {drawn}");
                    }
                    if *family == Family::Custom && look == ChipLook::Minimal && tier == "full" {
                        let card = image.get_pixel(w / 2, 6).0;
                        let drawn = image
                            .enumerate_pixels()
                            .filter(|(x, y, _)| (22..54).contains(x) && (20..h - 20).contains(y))
                            .filter(|(_, _, pixel)| {
                                (0..3).any(|c| pixel.0[c].abs_diff(card[c]) > 60)
                            })
                            .count();
                        assert!(drawn > 40, "{context} painted no widget icon: {drawn}");
                    }
                    let mut lit = 0;
                    // Everything inside the pill, clear of its border and round ends.
                    let radius = h as f32 / 2.0;
                    let inset = (0..h)
                        .map(|y| {
                            let (dy, reach) = (y as f32 + 0.5 - radius, radius - 6.0);
                            (dy.abs() < reach)
                                .then(|| (radius - (reach * reach - dy * dy).sqrt()).ceil() as u32)
                        })
                        .collect::<Vec<_>>();
                    for (x, y, pixel) in image.enumerate_pixels() {
                        if inset[y as usize].is_none_or(|end| x < end || x >= w - end) {
                            continue;
                        }
                        let [b, g, r, _] = pixel.0.map(i32::from);
                        if pair.is_some() {
                            assert!(
                                (r - g).abs() <= 2 && (b - (128 - r / 2)).abs() <= 3,
                                "{context} leaves the system pair: {:?}",
                                (r, g, b)
                            );
                        }
                        // Primary ink is near white on dark and near black on light.
                        lit += u32::from(if dark { g > 190 } else { g < 90 });
                    }
                    assert!(
                        lit > 20 || icons_only,
                        "{context} painted no readable content"
                    );
                    if let Some(dir) = &dump {
                        for pixel in image.pixels_mut() {
                            pixel.0.swap(0, 2);
                        }
                        image
                            .save(dir.join(format!("{theme}_{name}_{look:?}_{tier}.png")))
                            .expect("save preview");
                    }
                }
            }
        }
    }
}
