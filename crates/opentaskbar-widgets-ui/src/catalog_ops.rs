//! Widget catalog operations, `DockWidgetService` / `DockWidgetOption` parity.
//!
//! Metadata lives in [`super::registry`]; this module keeps persisted-settings
//! access (the `extra` bridge) and the installed-widget view. JSON round-tripping
//! means a key works whether it is a typed `DockSettings` field or an `extra` key.
#![allow(clippy::needless_continue)]

use opentaskbar_core::settings::{AiUsageRing, DockSettings};

/// Built-in catalog cards and dynamically registered custom widgets, in category order.
pub fn catalog() -> Vec<super::registry::WidgetDescriptorHandle> {
    super::registry::catalog_widgets().collect()
}

/// One normalization rule for settings keys and widget IDs: lowercase, drop `_`/`-`.
pub fn compact_id(id: &str) -> String {
    id.chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn keys_match(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let mut ai = a
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase);
    let mut bi = b
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) if ac == bc => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Reads a key from an already serialized settings object. Lets multi-key readers serialize
/// `DockSettings` once instead of once per key.
pub fn setting_value_from(root: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    if let Some(v) = root.get(key) {
        return Some(v.clone());
    }
    // Serialized reference-style keys are PascalCase; callers may use snake_case or lowercase aliases.
    root.as_object().and_then(|m| {
        m.iter()
            .find(|(k, _)| keys_match(k, key))
            .map(|(_, v)| v.clone())
    })
}

fn compact_ascii_key<'a>(key: &str, buf: &'a mut [u8; 64]) -> Option<&'a str> {
    let mut len = 0usize;
    for b in key.bytes() {
        if b == b'_' || b == b'-' {
            continue;
        }
        if !b.is_ascii() || len >= buf.len() {
            return None;
        }
        buf[len] = b.to_ascii_lowercase();
        len += 1;
    }
    std::str::from_utf8(&buf[..len]).ok()
}

/// Reads a settings key from `DockSettings` without allocating a full JSON snapshot on the hot
/// path. The typed-authority keys (`WeatherUnit`, `AiUsageRing`,
/// `IgnoredWirelessDevices`, `WirelessBatteryListenOnly`) resolve from their typed field
/// *before* `extra` is consulted: the typed field is the single authority for those keys,
/// and a stale `extra` copy (retired on load by the core schema migration) must never
/// shadow it. Every other key keeps the historical order below, `extra` first, then the
/// remaining hot typed fields and known `extra`-only keys, falling back to full JSON
/// serialization only for unlisted keys.
pub fn setting_value(settings: &DockSettings, key: &str) -> Option<serde_json::Value> {
    let mut buf = [0u8; 64];
    let compact = compact_ascii_key(key, &mut buf);
    if let Some(compact) = compact {
        use opentaskbar_core::settings::{AiUsageRing, TemperatureUnit};
        use serde_json::Value;
        match compact {
            // Typed-authority keys win over any `extra` copy; resolved here so
            // the stale-shadow case never reaches the `extra` lookup below.
            "weatherunit" => {
                let name = match settings.weather_unit {
                    TemperatureUnit::Celsius | TemperatureUnit::Unknown => "Celsius",
                    TemperatureUnit::Fahrenheit => "Fahrenheit",
                };
                return Some(Value::String(name.to_owned()));
            }
            "aiusagering" => {
                let name = match settings.ai_usage_ring {
                    AiUsageRing::Highest => "Highest",
                    AiUsageRing::Session => "Session",
                    AiUsageRing::Weekly => "Weekly",
                    AiUsageRing::Unknown => "Unknown",
                };
                return Some(Value::String(name.to_owned()));
            }
            "ignoredwirelessdevices" => {
                return Some(Value::Array(
                    settings
                        .ignored_wireless_devices
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                ));
            }
            "wirelessbatterylistenonly" => {
                return Some(Value::Bool(settings.wireless_battery_listen_only));
            }
            _ => {}
        }
    }
    if let Some(v) = settings.extra.get(key) {
        return Some(v.clone());
    }
    if let Some((_, v)) = settings.extra.iter().find(|(k, _)| keys_match(k, key)) {
        return Some(v.clone());
    }
    if let Some(compact) = compact {
        use serde_json::Value;
        match compact {
            // Known `extra`-only keys: already checked above, so avoid serializing `DockSettings`.
            "aiusageringoverrides"
            | "wirelessbatterykindoverrides"
            | "weathercompactmode"
            | "prayercompactmode"
            | "prayercountdownhours"
            | "netspeedcompactmode"
            | "netspeedperappusage"
            | "quicknotesshowtitle"
            | "twitchchannels"
            | "kickchannels"
            | "storagecompactmode"
            | "customwidgetconsent"
            | "customwidgeticons"
            | "audiooutputdevice"
            | "widgetaliases"
            | "dynamicislandidlemode"
            | "dynamicislandcloseddisplay"
            | "dynamicislandhoverexpand"
            | "dynamicislandhoverdelayms"
            | "dynamicislandautoclosesecs"
            | "dynamicislandfollowmouse"
            | "dynamicislandscale"
            | "hudvolumeenabled"
            | "hudbrightnessenabled"
            | "hudcapslockenabled"
            | "hudkeyboardlangenabled"
            | "hudpowerenabled"
            | "hudnetworkenabled"
            | "hudbluetoothenabled"
            | "huddurationms"
            | "islandnotificationsenabled"
            | "islandnotificationsdurationms"
            | "islandnotificationsrespectfocus"
            | "islandnotificationsmutedapps"
            | "shelfenabled"
            | "shelfmaxitems"
            | "clipboardhistoryenabled"
            | "clipboardmaxitems"
            | "clipboardignoresensitive"
            | "smartocrenabled"
            | "quickscreenshotenabled"
            | "mediawaveformenabled"
            | "medialyricsenabled"
            | "medialyricspillenabled"
            | "todoremindersenabled"
            | "todoicalurl"
            | "todoicalpollminutes"
            | "privacyindicatorsenabled"
            | "wirelessmultibrandenabled"
            | "wirelessdisabledvendors"
            | "islandtogglehotkey"
            | "ocrhotkey"
            | "screenshothotkey"
            | "clipboardhotkey"
            | "dockcontentedgepad"
            | "audiowheelvolume"
            | "volumewheelstep"
            | "mediaplayerflyout"
            | "mediahidewhenidle"
            | "brightnessunison"
            | "brightnessshowpercent"
            | "brightnesswheelenabled"
            | "brightnesswheelstep"
            | "screentimetrackingenabled"
            | "screentimechipstyle"
            | "screentimedailygoalsecs"
            | "screentimedurationformat" => return None,
            _ if opentaskbar_core::settings::WidgetInsight::ALL
                .iter()
                .any(|insight| insight.key().eq_ignore_ascii_case(compact)) =>
            {
                return None;
            }
            // Remaining hot typed fields accessed by widget chip/flyout/layout
            // renderers; checked after `extra` as before (not typed-authority keys).
            "weathercity" => return Some(Value::String(settings.weather_city.clone())),
            "wirelessbatterylowthreshold" => {
                return Some(Value::from(settings.wireless_battery_low_threshold));
            }
            "wirelessbatterydevicealerts" => {
                return serde_json::to_value(&settings.wireless_battery_device_alerts).ok();
            }
            "wirelessbatterypollseconds" => {
                return Some(Value::from(settings.wireless_battery_poll_seconds));
            }
            "wirelessbatteryappearance" => {
                return Some(Value::String(
                    settings.wireless_battery_appearance.as_str().to_owned(),
                ));
            }
            "wirelessdevicealiases" => {
                return serde_json::to_value(&settings.wireless_device_aliases).ok();
            }
            "installedwidgets" => {
                return Some(Value::Array(
                    settings
                        .installed_widgets
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                ));
            }
            "widgetdensityoverrides" => {
                return serde_json::to_value(&settings.widget_density_overrides).ok();
            }
            _ => {}
        }
    }
    setting_value_from(&serde_json::to_value(settings).ok()?, key)
}

/// Borrowed counterpart of [`setting_value`] for keys stored in `extra`.
///
/// Uses the same exact-key-then-alias lookup as `setting_value` but returns a
/// reference instead of cloning the JSON value, so hot render paths can compare
/// a cached resolution against the live setting without allocating.
pub fn setting_extra_value<'a>(
    settings: &'a DockSettings,
    key: &str,
) -> Option<&'a serde_json::Value> {
    if let Some(value) = settings.extra.get(key) {
        return Some(value);
    }
    settings
        .extra
        .iter()
        .find(|(k, _)| keys_match(k, key))
        .map(|(_, value)| value)
}

pub fn setting_str(settings: &DockSettings, key: &str) -> Option<String> {
    setting_value(settings, key)
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|s| !s.is_empty())
}

pub fn setting_bool(settings: &DockSettings, key: &str, default: bool) -> bool {
    setting_value(settings, key)
        .and_then(|v| v.as_bool())
        .unwrap_or(default)
}

pub fn setting_i64(settings: &DockSettings, key: &str, default: i64) -> i64 {
    setting_value(settings, key)
        .and_then(|v| v.as_i64())
        .unwrap_or(default)
}

/// Settings key: the mouse wheel over the Audio widget changes the volume. Replaces the
/// legacy `wheel_volume_enabled` field, which only ever governed dock-background
/// scrolling (since removed) and is saved as `false` for most users.
pub const AUDIO_WHEEL_VOLUME_SETTING: &str = "AudioWheelVolume";

/// Whether wheeling over the Audio widget changes the volume (on by default).
pub fn audio_wheel_volume_enabled(settings: &DockSettings) -> bool {
    setting_bool(settings, AUDIO_WHEEL_VOLUME_SETTING, true)
}

/// Settings key of the volume change per mouse-wheel detent over the Audio widget.
pub const VOLUME_WHEEL_STEP_SETTING: &str = "VolumeWheelStep";
pub const VOLUME_WHEEL_STEP_DEFAULT: u32 = 5;
pub const VOLUME_WHEEL_STEP_MAX: u32 = 10;

/// Volume percent per wheel detent, clamped to `1..=VOLUME_WHEEL_STEP_MAX`.
pub fn volume_wheel_step(settings: &DockSettings) -> u32 {
    let step = setting_i64(
        settings,
        VOLUME_WHEEL_STEP_SETTING,
        i64::from(VOLUME_WHEEL_STEP_DEFAULT),
    )
    .clamp(1, i64::from(VOLUME_WHEEL_STEP_MAX));
    u32::try_from(step).unwrap_or(VOLUME_WHEEL_STEP_DEFAULT)
}

/// Settings key of the opt-in "hide the Media widget while nothing is playing or paused".
pub const MEDIA_HIDE_WHEN_IDLE_SETTING: &str = "MediaHideWhenIdle";

/// Whether the dock hides the Media widget while no player has a playing or paused item.
pub fn media_hide_when_idle(settings: &DockSettings) -> bool {
    setting_bool(settings, MEDIA_HIDE_WHEN_IDLE_SETTING, false)
}

/// Settings key of the comma-separated / JSON-array Twitch channel logins.
pub const TWITCH_CHANNELS_SETTING: &str = "TwitchChannels";

/// Normalized Twitch channel logins configured by the user (`[a-z0-9_]{1,25}`, max 12).
pub fn twitch_channels(settings: &DockSettings) -> Vec<String> {
    super::telemetry::twitch_channels_from_value(
        setting_value(settings, TWITCH_CHANNELS_SETTING).as_ref(),
    )
}

/// Settings key of the comma-separated / JSON-array Kick channel slugs.
pub const KICK_CHANNELS_SETTING: &str = "KickChannels";

/// Normalized Kick channel slugs configured by the user (`[a-z0-9_-]{1,32}`, max 12).
pub fn kick_channels(settings: &DockSettings) -> Vec<String> {
    super::telemetry::kick_channels_from_value(
        setting_value(settings, KICK_CHANNELS_SETTING).as_ref(),
    )
}

/// Compact chip readout shared by the Direct2D dock chip and Settings card preview.
pub fn kick_chip_label(
    configured: bool,
    live_count: u16,
    channel_count: u16,
    primary_viewers: Option<u64>,
    primary_followers: Option<u64>,
) -> String {
    opentaskbar_ui::chip_spec::stream_offline_count_label(
        configured,
        live_count,
        channel_count,
        primary_viewers,
        primary_followers,
    )
}

/// Edit the same map and provider aliases that `resolved_ai_usage_ring` reads.
/// Clear shadowed entries too, so resetting the last override cannot revive one.
pub fn set_ai_usage_ring_override(
    settings: &mut DockSettings,
    provider: &str,
    ring: Option<AiUsageRing>,
) {
    const KEY: &str = "AiUsageRingOverrides";
    let provider = super::canonical_widget_id(provider);
    // An exact key wins. Otherwise the first matching spelling wins.
    let active_key = settings
        .extra
        .keys()
        .filter(|key| keys_match(key, KEY))
        .min_by_key(|key| key.as_str() != KEY)
        .cloned()
        .unwrap_or_else(|| KEY.to_owned());
    settings.extra.retain(|key, value| {
        if !keys_match(key, KEY) {
            return true;
        }
        let Some(map) = value.as_object_mut() else {
            return true;
        };
        map.retain(|id, _| !super::canonical_widget_id(id.trim()).eq_ignore_ascii_case(provider));
        // Keep the active map in place. Removing it, even temporarily, can
        // expose another spelling's stale overrides for unrelated providers.
        key == &active_key || !map.is_empty()
    });
    if let Some(ring) = ring {
        let map = settings
            .extra
            .entry(active_key)
            .or_insert_with(|| serde_json::json!({}));
        if !map.is_object() {
            *map = serde_json::json!({});
        }
        map[provider] = serde_json::Value::from(match ring {
            AiUsageRing::Highest | AiUsageRing::Unknown => "Highest",
            AiUsageRing::Session => "Session",
            AiUsageRing::Weekly => "Weekly",
        });
    } else if settings
        .extra
        .get(&active_key)
        .and_then(serde_json::Value::as_object)
        .is_some_and(serde_json::Map::is_empty)
        && !settings
            .extra
            .keys()
            .any(|key| key != &active_key && keys_match(key, KEY))
    {
        settings.extra.shift_remove(&active_key);
    }
}

/// Writes a settings key through JSON so it lands in a typed field when one has
/// been added, or in `extra` otherwise. Falls back to a direct `extra` insert if
/// the round-trip fails.
pub fn set_setting(settings: &mut DockSettings, key: &str, value: serde_json::Value) {
    // `extra`-backed widget settings are the common case: write the stored key
    // in place instead of serializing and rebuilding every field. A one-key
    // probe decides it, so a typed field with the same name keeps winning
    // exactly like it does in the round-trip below. The typed-authority keys of
    // `setting_value` are excluded because a stale `extra` copy may shadow them.
    let mut buf = [0u8; 64];
    let typed_authority = compact_ascii_key(key, &mut buf).is_some_and(|compact| {
        matches!(
            compact,
            "weatherunit" | "aiusagering" | "ignoredwirelessdevices" | "wirelessbatterylistenonly"
        )
    });
    if !typed_authority {
        let mut probe = serde_json::Map::new();
        probe.insert(key.to_owned(), value.clone());
        if serde_json::from_value::<DockSettings>(serde_json::Value::Object(probe))
            .is_ok_and(|probe| probe.extra.contains_key(key))
        {
            // No typed field claims the key: keep an existing spelling of it.
            let existing = settings.extra.keys().find(|k| keys_match(k, key)).cloned();
            settings
                .extra
                .insert(existing.unwrap_or_else(|| key.to_owned()), value);
            return;
        }
    }
    if let Ok(mut v) = serde_json::to_value(&*settings) {
        let actual = v
            .as_object()
            .and_then(|m| m.keys().find(|k| keys_match(k, key)).cloned())
            .unwrap_or_else(|| key.to_owned());
        v[actual] = value.clone();
        if let Ok(next) = serde_json::from_value::<DockSettings>(v) {
            *settings = next;
            return;
        }
    }
    settings.extra.insert(key.to_owned(), value);
}

pub fn setting_string_list(settings: &DockSettings, key: &str) -> Vec<String> {
    setting_value(settings, key)
        .and_then(|v| v.as_array().cloned())
        .map(|a| {
            a.into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
