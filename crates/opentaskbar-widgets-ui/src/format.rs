use crate::*;
use opentaskbar_core::i18n::StrTranslationExt as _;

/// Locale-aware percentage formatting (`"{0}%"` in English, `"%{0}"` in Turkish, etc.).
/// Canonical definition lives in `opentaskbar-ui`'s chip specs (shared with
/// the dock cache-key details); re-exported for existing paths.
pub use opentaskbar_ui::chip_spec::format_percent;

/// Compact count for narrow widget chips.
pub(super) fn compact_count(value: u64) -> String {
    for (divisor, key) in [
        (1_000_000_000, "DeveloperCountB"),
        (1_000_000, "DeveloperCountM"),
        (1_000, "DeveloperCountK"),
    ] {
        if value >= divisor {
            let tenths = (value / (divisor / 100) + 5) / 10;
            let whole = tenths / 10;
            let digit = tenths % 10;
            let number = if digit == 0 {
                whole.to_string()
            } else {
                loc::t(loc::Key::DeveloperDecimal.args(&[&whole.to_string(), &digit.to_string()]))
            };
            return loc::t(key.arg(&number));
        }
    }
    value.to_string()
}

/// Returns `true` when `weekday` is empty or already present inside `date` (e.g.
/// `"Fri, Nov 27"` + `"Fri"`), preventing duplicate weekday rendering on the Clock chip.
pub fn clock_weekday_is_redundant(date: &str, weekday: &str) -> bool {
    let wd = weekday.trim();
    if wd.is_empty() {
        return true;
    }
    if wd.is_ascii() {
        return date.split_whitespace().any(|word| {
            let trimmed = word.trim_matches(|ch: char| !ch.is_alphanumeric());
            trimmed.eq_ignore_ascii_case(wd)
        });
    }
    let wd = wd.to_lowercase();
    date.split_whitespace().any(|word| {
        word.trim_matches(|ch: char| !ch.is_alphanumeric())
            .to_lowercase()
            == wd
    })
}

/// Locale-aware percentage label for a `0.0..=1.0` day progress ratio.
pub fn day_progress_percent_text(ratio: f32) -> String {
    format_percent((ratio.clamp(0.0, 1.0) * 100.0).round() as u32)
}

pub fn network_speed_text(value: Option<u64>) -> String {
    value.map_or_else(
        || loc::t(loc::Key::SystemDataUnavailable).to_owned(),
        telemetry::format_speed,
    )
}

pub fn network_speed_text_with(
    value: Option<u64>,
    unit: opentaskbar_core::settings::NetSpeedUnit,
    decimals: bool,
) -> String {
    let bits = unit.resolved() == opentaskbar_core::settings::NetSpeedUnit::Bits;
    value.map_or_else(
        || loc::t(loc::Key::SystemDataUnavailable).to_owned(),
        |bps| telemetry::format_speed_with(bps, bits, decimals),
    )
}

pub fn network_total_text(value: Option<u64>, current_sample: bool) -> String {
    if current_sample {
        value.map_or_else(
            || loc::t(loc::Key::SystemDataUnavailable).to_owned(),
            telemetry::format_bytes,
        )
    } else {
        loc::t(loc::Key::SystemDataUnavailable).to_owned()
    }
}

/// One battery charging wave cycle; the wave phase restarts at its end.
pub const BATTERY_WAVE_CYCLE_MS: u128 = 1600;
/// The charging wave advances one discrete phase step every 67 ms (~15 FPS), so
/// repainting more often than this never changes a pixel.
pub const BATTERY_WAVE_STEP_MS: u128 = 67;
/// Repaint cadence of the wave: every second phase step (7.5 Hz). The phase is
/// time-based, so this only halves the frames; the wave moves at the same speed.
pub const BATTERY_WAVE_WAKE_STEP_MS: u128 = BATTERY_WAVE_STEP_MS * 2;

/// Delay until just past the next battery wave wake boundary (or the cycle wrap),
/// so the animation timer wakes at most ~7.5 times/s instead of at monitor Hz.
/// Same one-shot alignment idiom as the seconds clock timer: a couple of ms past
/// the boundary so the repaint never reads the previous phase.
pub fn battery_wave_next_tick_ms(elapsed: Duration) -> u32 {
    let in_cycle = elapsed.as_millis() % BATTERY_WAVE_CYCLE_MS;
    let next_boundary = ((in_cycle / BATTERY_WAVE_WAKE_STEP_MS + 1) * BATTERY_WAVE_WAKE_STEP_MS)
        .min(BATTERY_WAVE_CYCLE_MS);
    u32::try_from(next_boundary - in_cycle + 2).unwrap_or(u32::MAX)
}

pub fn battery_wave_phase_with_os(
    settings: &DockSettings,
    present: bool,
    charging: bool,
    elapsed: Duration,
    os_animations: bool,
) -> f32 {
    if present
        && charging
        && resolve_motion_policy(
            settings.animations_enabled,
            settings.focus_mode,
            os_animations,
        )
        .allows_motion()
    {
        (((elapsed.as_millis() % BATTERY_WAVE_CYCLE_MS) / BATTERY_WAVE_STEP_MS) as f32) / 24.0
    } else {
        0.0
    }
}

pub fn battery_wave_phase(
    settings: &DockSettings,
    present: bool,
    charging: bool,
    elapsed: Duration,
) -> f32 {
    battery_wave_phase_with_os(
        settings,
        present,
        charging,
        elapsed,
        opentaskbar_platform::win32_helpers::client_area_animations_enabled(),
    )
}

/// CPU/RAM/GPU threshold coloring with a widget-specific base color.
pub fn threshold_color(pal: &opentaskbar_design::Palette, pct: u32, base: Rgb) -> Rgb {
    if pct >= 90 {
        pal.danger
    } else if pct >= 75 {
        pal.warning
    } else {
        base
    }
}

/// Theme-aware brand color for AI usage chips: keeps vibrant hues in Dark mode and uses
/// high-contrast darkened shades in Light mode so logos never wash out on light glass.
pub fn ai_provider_color_for_theme(id: &str, is_dark: bool) -> Rgb {
    if is_dark {
        match id {
            "aiusage_claude" => (0xd9, 0x77, 0x57),
            "aiusage_codex" => (0x8d, 0x99, 0xff),
            "aiusage_opencode" => (0x58, 0xd8, 0xb2),
            "aiusage_copilot" => (0x9f, 0x9f, 0xf2),
            "aiusage_deepseek" => (0x4d, 0x6b, 0xfe),
            "aiusage_ollama" => (0xeb, 0xeb, 0xe9),
            "aiusage_kimi" => (0x73, 0xa8, 0xff),
            "aiusage_openrouter" => (0xb7, 0x9b, 0xf8),
            "aiusage_cursor"
            | "dev_resend"
            | "dev_github_notifications"
            | "dev_github_activity"
            | "dev_github_overview" => (0xf3, 0xf4, 0xf6),
            "dev_linear" => (0x7c, 0x86, 0xff),
            "dev_supabase" => (0x3e, 0xcf, 0x8e),
            "dev_leetcode" => (0xff, 0xa1, 0x16),
            "dev_plausible" => (0x81, 0x8c, 0xf8),
            "dev_datafast" => (0xfb, 0x92, 0x3c),
            "dev_dub" => (0xe4, 0xe4, 0xe7),
            "social_youtube" => (0xff, 0x3b, 0x3b),
            "social_twitch" => (0xb5, 0x8c, 0xff),
            "social_kick" => (0x6f, 0xe2, 0x4a),
            "social_instagram" => (0xe1, 0x30, 0x6c),
            "social_x" => (0xf1, 0xf2, 0xf4),
            "fin_total_revenue" => (0x34, 0xd3, 0x99),
            "fin_stripe" => (0x81, 0x8c, 0xf8),
            "fin_polar" => (0x60, 0xa5, 0xfa),
            "fin_lemon_squeezy" => (0xfb, 0xbf, 0x24),
            "fin_paddle" => (0x2d, 0xd4, 0xbf),
            "fin_gumroad" => (0xf4, 0x72, 0xb6),
            "fin_dodo" => (0xfb, 0x92, 0x3c),
            "fin_shopify" => (0x95, 0xbf, 0x47),
            "kick" => (0x53, 0xfc, 0x18),
            _ => (0xaa, 0xb2, 0xc0),
        }
    } else {
        match id {
            "aiusage_claude" => (0xc2, 0x5a, 0x38),
            "aiusage_codex" | "dev_linear" => (0x4f, 0x46, 0xe5),
            "aiusage_opencode" | "dev_supabase" => (0x05, 0x96, 0x69),
            "aiusage_copilot" => (0x4f, 0x46, 0xe5),
            "aiusage_deepseek" => (0x25, 0x63, 0xeb),
            "aiusage_ollama" => (0x25, 0x25, 0x25),
            "aiusage_kimi" => (0x16, 0x4e, 0xc7),
            "aiusage_openrouter" => (0x7c, 0x3a, 0xed),
            "aiusage_cursor"
            | "dev_resend"
            | "dev_github_notifications"
            | "dev_github_activity"
            | "dev_github_overview"
            | "dev_dub" => (0x18, 0x18, 0x1b),
            "dev_leetcode" => (0xd9, 0x77, 0x06),
            "dev_plausible" => (0x4f, 0x46, 0xe5),
            "dev_datafast" => (0xea, 0x58, 0x0c),
            "social_youtube" => (0xdc, 0x26, 0x26),
            "social_twitch" => (0x8a, 0x43, 0xf0),
            "social_kick" => (0x2f, 0xa8, 0x0c),
            "social_instagram" => (0xd6, 0x24, 0x9f),
            "social_x" => (0x15, 0x17, 0x1c),
            "fin_total_revenue" => (0x05, 0x96, 0x69),
            "fin_stripe" => (0x63, 0x5b, 0xff),
            "fin_polar" => (0x00, 0x62, 0xff),
            "fin_lemon_squeezy" => (0xb4, 0x53, 0x09),
            "fin_paddle" => (0x0f, 0x76, 0x6e),
            "fin_gumroad" => (0xdb, 0x27, 0x77),
            "fin_dodo" => (0xea, 0x58, 0x0c),
            "fin_shopify" => (0x4d, 0x7c, 0x0f),
            "kick" => (0x15, 0x80, 0x3d),
            _ => (0x47, 0x55, 0x69),
        }
    }
}

/// Formats a minute-of-day (`0..1440`) as `HH:MM` or `h:MM AM/PM`.
pub fn time_of_day_text(minutes: u32, clock_24_hour: bool) -> String {
    let total = minutes % 1440;
    let hour = total / 60;
    let minute = total % 60;
    if clock_24_hour {
        format!("{hour:02}:{minute:02}")
    } else {
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        let period = if hour < 12 {
            loc::t(loc::Key::ClockAm)
        } else {
            loc::t(loc::Key::ClockPm)
        };
        format!("{h12}:{minute:02} {period}")
    }
}
