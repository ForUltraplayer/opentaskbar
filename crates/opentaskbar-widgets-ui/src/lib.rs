//! Unified widget registry, runtime state, and reference parity `DockFlyout` builders.
//!
//! Built-in catalog categories:
//! - `Time & Weather`    (9): `clock`, `prayer`, `weather`, `dayprogress`, `weekprogress`, `monthprogress`, `yearprogress`, `stopwatch`, `countdown`
//! - `System & Hardware` (6): `stats`, `netspeed`, `battery`, `powermode`, `bluetoothbattery`, `storage`
//! - `AI Quotas`         (9): `aiusage_claude`, `aiusage_codex`,
//!   `aiusage_opencode`, `aiusage_copilot`, `aiusage_deepseek`,
//!   `aiusage_ollama`, `aiusage_kimi`, `aiusage_openrouter`, `aiusage_cursor`
//! - `Media & Controls`  (5): `media`, `audio`, `brightness`, `quicksettings`, `keyboard`
//! - `Productivity`      (8): `focus`, `awake`, `screenshot`, `quicknotes`, `todo`, `filedrop`, `clipboardhistory`, `email`
//! - `Finance`           (3): `currency`, `crypto`, `stockmarket`
//! - `Developer`         (12): `gitstatus`, `githubactivity`, `dev_plausible`, `dev_datafast`,
//!   `dev_dub`, `dev_resend`, `dev_linear`, `dev_supabase`, `dev_github_notifications`,
//!   `dev_github_activity`, `dev_github_overview`, `dev_leetcode`
//!
//! Folder Stacks and App Groups are dock-only helpers; Show Desktop is a shell action.
//! User-created widgets are loaded dynamically and are not part of these built-in counts.
//!
//! Core widget telemetry providers, media/lyrics state machines, diagnostics,
//! raw UIA helpers, bounded artwork decoding, hover coordination, ambient
//! palette extraction, and poll snapshot caching live in the standalone
//! `opentaskbar-widgets` crate (zero `gpui` dependency) and are re-exported
//! here alongside the registry/catalog metadata and dock/flyout adapters.
#![cfg(windows)]
// Legacy lint debt carried over from `opentaskbar-app`; new code must satisfy
// the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::bool_to_int_with_if)]
#![allow(clippy::duplicated_attributes)]
#![allow(clippy::multiple_crate_versions)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// Public API is re-exported for the dock and UI layers. Most of those re-exports are used by
// other crates / test harnesses only, so silence `dead_code` at the re-export sites below.
#![allow(unused_imports)]

pub mod awake;
pub mod catalog_ops;
pub mod clipboard_cache;
pub mod custom_widgets;
pub mod focus_break;
mod local_store;
pub mod local_widgets;
pub mod opencode;
pub mod power_mode;
#[doc(hidden)]
pub mod preview_fixtures;
pub mod registry;
pub mod reminders;
pub mod screen_time;
pub mod shutdown_timer;
pub mod sticky_notes;
mod system_info;
pub mod weather_style;
pub mod widget_icons;
pub mod widget_screenshot;
pub mod wireless_battery_flyout;

pub use opentaskbar_widgets::{
    diagnostics, hover, lyrics, media_ambient, uia_raw, widget_snapshot,
};

pub mod media_ext {
    pub use opentaskbar_widgets::media_ext::*;
}

pub mod telemetry {
    pub use opentaskbar_widgets::telemetry::*;

    /// Spawns the single background prayer-time transaction and wakes `live_update`
    /// when the refresh completes.
    pub fn request_prayer_refresh(
        state: &std::sync::Arc<std::sync::Mutex<PrayerRuntime>>,
        key: PrayerRefreshKey,
        manual: bool,
        live_update: &std::sync::Arc<
            std::sync::Mutex<Option<opentaskbar_ui::flyout::LiveUpdateHandle>>,
        >,
    ) {
        let live_update = std::sync::Arc::clone(live_update);
        opentaskbar_widgets::telemetry::request_prayer_refresh_with(
            state,
            key,
            manual,
            move || {
                if let Ok(slot) = live_update.lock()
                    && let Some(handle) = slot.as_ref()
                {
                    handle.notify();
                }
            },
        );
    }

    /// Spawns the single background Markets fetch (Binance + ER-API) for `symbols` and wakes
    /// `live_update` when the refresh finishes.
    pub fn request_markets_refresh(
        state: &std::sync::Arc<std::sync::Mutex<MarketsCache>>,
        symbols: &[String],
        manual: bool,
        live_update: &std::sync::Arc<
            std::sync::Mutex<Option<opentaskbar_ui::flyout::LiveUpdateHandle>>,
        >,
    ) -> bool {
        let live_update = std::sync::Arc::clone(live_update);
        opentaskbar_widgets::telemetry::request_markets_refresh_with(
            state,
            symbols,
            manual,
            move || {
                if let Ok(slot) = live_update.lock()
                    && let Some(handle) = slot.as_ref()
                {
                    handle.notify();
                }
            },
        )
    }
}

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    AiUsageRing, AppTheme, AutoHideMode, ClockDateLayout, DockAppGroup, DockSettings,
    WidgetDensityMode,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

use opentaskbar_design as design;
use opentaskbar_design::tokens::resolve_motion_policy;
use opentaskbar_design::{self, Rgb};
use opentaskbar_platform::{brightness, icon_cache, pins, toast, wireless_battery};
use opentaskbar_ui::chip_spec::{SystemStatColumn, WidgetChipSpec, WidgetIcon};
use opentaskbar_ui::flyout::{
    self, BarTone, FlyoutBlock, FlyoutIcon, FlyoutSpec, LiveEvent, LiveOutcome,
};
use opentaskbar_ui::menu::BorderStyle;
use telemetry::{BluetoothBatteryDevice, BluetoothDeviceKind};

pub use awake::CaffeineMood;
pub use catalog_ops::{
    AUDIO_WHEEL_VOLUME_SETTING, KICK_CHANNELS_SETTING, MEDIA_HIDE_WHEN_IDLE_SETTING,
    TWITCH_CHANNELS_SETTING, VOLUME_WHEEL_STEP_MAX, VOLUME_WHEEL_STEP_SETTING,
    audio_wheel_volume_enabled, catalog, compact_id, kick_channels, kick_chip_label,
    media_hide_when_idle, set_setting, setting_bool, setting_i64, setting_str, setting_string_list,
    setting_value, setting_value_from, twitch_channels, volume_wheel_step,
};
pub use focus_break::{
    FocusEvent, FocusPhase, FocusSession, SharedFocusSession, format_mm_secs, play_break_chime,
};
pub use hover::{HOVER_INTENT_MS, HoverChange, HoverPhase, SUPPRESS_MS, WidgetHoverCoordinator};
pub use media_ext::{
    AudioAppSession, MediaDetails, MediaDrag, MediaTimeline, TimelineSample, confirm_seek,
    format_time as format_media_time, get_details as get_media_details, playing_glyph, seek_ratio,
    volume_from_wheel, volume_from_wheel_step,
};
pub use opentaskbar_widgets::{
    MediaChipControls, MediaTimelineRowLayout, media_chip_art_span, media_chip_controls,
    media_timeline_row_layout,
};
pub use registry::{
    BLUETOOTH_MAX_TILES, SOCIAL_CHIP_CHROME_DIPS, STATS_MIN_COLUMN_DIPS, StatsColumnLayout,
    StatsRowLayout, WIDGET_ALIASES, WIDGET_CATEGORIES, WidgetDescriptor, WidgetDescriptorHandle,
    active_widgets, bluetooth_tile_at, bluetooth_tile_span, bluetooth_width_dips,
    brightness_width_dips, builtin_widget_id, canonical_widget_id, catalog_widgets,
    category_i18n_key, clock_width_dips, descriptor_for, netspeed_compact, netspeed_width_dips,
    netspeed_width_dips_for, netspeed_width_dips_for_settings, period_progress_width_dips,
    prayer_width_dips, prayer_width_dips_for, social_chip_width_dips, stats_column_layout,
    stats_row_layout, stats_width_dips, storage_width_dips, storage_width_dips_for,
    weather_icon_only, weather_show_range, weather_width_dips, weather_width_dips_for,
    widget_descriptor, widget_has_flyout, widget_has_hover_flyout, widget_name,
};
pub use resource_styles::{
    build_storage_entries, format_storage_metric, format_storage_pair, format_storage_value,
    sample_stats_histories, stats_opt_in_tone, stats_width_dips_for_appearance,
    storage_opt_in_tone, storage_width_dips_for_appearance,
};
pub use telemetry::{
    AudioFetch, WeatherKind, active_keyboard_code, active_keyboard_hkl, adjust_audio_volume,
    audio_snapshot, audio_snapshot_peek, day_progress_for, day_progress_metrics, empty_recycle_bin,
    get_audio_state, invalidate_audio_cache, is_recycle_bin_non_empty, sample_battery,
    sample_drives, set_audio_volume, set_audio_volume_preserving_mute, toggle_audio_mute,
    weekday_short_name,
};
pub use widget_snapshot::{POLL_TTL, SNAPSHOT_TTL, WidgetPollSnapshot};

mod chip_looks;
pub use chip_looks::{
    analytics_sample_metrics, clock_after, control_look_data, fill_look_sample,
    fill_personal_sample, fill_preview_look_sample, fill_quote_sample,
};
mod chips;
pub use chips::clock_chip_spec;
mod crypto;
mod currency;
pub mod developer;
mod email;
mod flyout_detail;
mod format;
mod git_status;
mod github_activity;
pub mod insights;
mod island;
pub mod island_productivity;
pub mod island_quotes;
pub mod island_system;
mod live_card;
mod model;
mod net_monitor_client;
pub mod personalize;
mod poll_deadlines;
pub mod resource_styles;
mod runtime;
pub use runtime::ChipSpecSource;
mod stock_market;

pub use self::chips::*;
pub use self::crypto::*;
pub use self::currency::*;
pub use self::email::*;
pub use self::flyout_detail::*;
pub use self::format::*;
pub use self::git_status::*;
pub use self::github_activity::*;
pub use self::island::*;
pub use self::live_card::*;
pub use self::model::*;
pub use self::net_monitor_client::*;
pub use self::runtime::*;
pub use self::stock_market::*;

#[cfg(test)]
mod team_b_flyout_dump_tests;
#[cfg(test)]
mod tests;
