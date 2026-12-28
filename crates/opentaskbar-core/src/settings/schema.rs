// Best-effort backup/rename/attribute cleanup: these helpers migrate or replace a
// user's settings file, and a failed cleanup must not hide the original I/O result.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use std::hash::BuildHasher;

use crate::settings::*;

pub fn is_retired_widget(id: &str) -> bool {
    let trimmed = id.trim();
    RETIRED_WIDGET_IDS
        .iter()
        .any(|retired| trimmed.eq_ignore_ascii_case(retired) || eq_compact_ascii(trimmed, retired))
}

pub fn map_string_array(value: &mut Value, mut convert: impl FnMut(&str) -> Vec<String>) {
    let Some(items) = value.as_array_mut() else {
        return;
    };
    let mut next = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item.as_str() {
            Some(text) => next.extend(convert(text).into_iter().map(Value::String)),
            None => next.push(item.clone()),
        }
    }
    *items = next;
}

pub fn filter_object_keys(value: &mut Value, mut keep: impl FnMut(&str) -> bool) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    map.retain(|key, _| keep(key));
}

pub fn array_mentions(value: Option<&Value>, needle: &str) -> bool {
    value.and_then(Value::as_array).is_some_and(|items| {
        items.iter().any(|item| {
            item.as_str().is_some_and(|s| {
                s.eq_ignore_ascii_case(needle)
                    || s.eq_ignore_ascii_case(&format!("widget:{needle}"))
            })
        })
    })
}

pub fn dock_order_mentions_widget(value: Option<&Value>, needle: &str) -> bool {
    let widget_token = format!("widget:{needle}");
    value.and_then(Value::as_array).is_some_and(|items| {
        items.iter().any(|item| {
            item.as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&widget_token))
        })
    })
}

pub fn ai_bits(root: &Map<String, Value>) -> u32 {
    match root.get("AiUsageProviders") {
        // Overflow must not truncate into valid bits; treat it as no providers.
        Some(Value::Number(number)) => u32::try_from(number.as_u64().unwrap_or(0)).unwrap_or(0),
        // The reference persists [Flags] values as "Claude, Codex"; matching the whole string
        // against one widget id silently dropped every provider but one (or none).
        Some(Value::String(text)) => {
            parse_flag_names_text(text, &AI_PROVIDER_NAMES, ai_providers::ALL).unwrap_or(0)
        }
        _ => 0,
    }
}

pub fn ai_replacement(id: &str, enabled: &[String]) -> Vec<String> {
    if !id.eq_ignore_ascii_case("AiUsage") {
        return vec![id.to_owned()];
    }
    enabled.to_vec()
}

pub fn is_retired_list_widget(id: &str) -> bool {
    is_retired_widget(id) || is_retired_ai_provider_widget(id)
}

pub fn is_retired_dock_item(id: &str) -> bool {
    if is_retired_ai_provider_widget(id) {
        return true;
    }
    let trimmed = id.trim();
    if let Some((prefix, rest)) = trimmed.split_once(':')
        && prefix.eq_ignore_ascii_case("widget")
    {
        return is_retired_widget(rest);
    }
    false
}

pub fn strip_retired_json_arrays(obj: &mut Map<String, Value>) {
    for key in [
        "Widgets",
        "EnabledWidgets",
        "InstalledWidgets",
        "WidgetOrder",
    ] {
        if let Some(value) = obj.get_mut(key) {
            map_string_array(value, |id| {
                if is_retired_list_widget(id) {
                    Vec::new()
                } else {
                    vec![id.to_owned()]
                }
            });
        }
    }
    if let Some(value) = obj.get_mut("DockItemOrder") {
        map_string_array(value, |id| {
            if is_retired_dock_item(id) {
                Vec::new()
            } else {
                vec![id.to_owned()]
            }
        });
    }
}

pub fn expand_ai_usage_json_arrays(
    obj: &mut Map<String, Value>,
    enabled: &[String],
    all: &[String],
) {
    for key in ["Widgets", "EnabledWidgets"] {
        if let Some(value) = obj.get_mut(key) {
            map_string_array(value, |id| ai_replacement(id, enabled));
        }
    }
    for key in ["InstalledWidgets", "WidgetOrder"] {
        if let Some(value) = obj.get_mut(key) {
            map_string_array(value, |id| ai_replacement(id, all));
        }
    }
    if let Some(value) = obj.get_mut("DockItemOrder") {
        map_string_array(value, |id| {
            if id.eq_ignore_ascii_case("widget:AiUsage") {
                all.iter().map(|w| format!("widget:{w}")).collect()
            } else {
                vec![id.to_owned()]
            }
        });
    }
}

pub fn migrate_widget_lists(map: &mut Map<String, Value>) {
    // Remember what the legacy widget meant before removing it (reference mirrors these into buttons).
    // In `DockItemOrder`, only `widget:<id>` entries are retired widgets; bare `"search"` / `"tray"`
    // are live pinned shell-button tokens written by `apply_pinned_groups`.
    let mentioned = |id: &str| {
        [
            "Widgets",
            "EnabledWidgets",
            "InstalledWidgets",
            "WidgetOrder",
        ]
        .iter()
        .any(|key| array_mentions(map.get(*key), id))
            || dock_order_mentions_widget(map.get("DockItemOrder"), id)
    };
    let legacy_buttons = [
        ("Search", "ShowSearchButton"),
        ("Desktops", "ShowTaskViewButton"),
        ("Tray", "ShowTrayButton"),
    ]
    .map(|(widget, key)| {
        let seen = mentioned(widget);
        let enabled = array_mentions(map.get("Widgets"), widget)
            || array_mentions(map.get("EnabledWidgets"), widget);
        (key, seen, enabled)
    });

    strip_retired_json_arrays(map);
    if let Some(value) = map.get_mut("WidgetDensityOverrides") {
        filter_object_keys(value, |key| !is_retired_list_widget(key));
    }
    if let Some(value) = map.get_mut("DynamicIslandPlacements") {
        filter_object_keys(value, |key| !is_retired_list_widget(key));
    }
    if let Some(value) = map.get_mut("DynamicIslandWidgetOrders")
        && let Some(orders) = value.as_object_mut()
    {
        for list in orders.values_mut() {
            map_string_array(list, |id| {
                if is_retired_list_widget(id) {
                    Vec::new()
                } else {
                    vec![id.to_owned()]
                }
            });
        }
    }
    if let Some(profiles) = map.get_mut("Profiles").and_then(Value::as_array_mut) {
        for profile in profiles.iter_mut().filter_map(Value::as_object_mut) {
            strip_retired_json_arrays(profile);
        }
    }

    for (key, seen, enabled) in legacy_buttons {
        if seen {
            map.insert(key.to_owned(), Value::Bool(enabled));
        }
    }
}

pub fn migrate_ai_usage(map: &mut Map<String, Value>) {
    let bits = ai_bits(map);
    let enabled: Vec<String> = ai_providers::WIDGETS
        .iter()
        .filter(|(bit, _)| bits & *bit != 0)
        .map(|(_, id)| (*id).to_owned())
        .collect();
    let all: Vec<String> = ai_providers::WIDGETS
        .iter()
        .map(|(_, id)| (*id).to_owned())
        .collect();

    expand_ai_usage_json_arrays(map, &enabled, &all);
    if let Some(densities) = map
        .get_mut("WidgetDensityOverrides")
        .and_then(Value::as_object_mut)
        && let Some(density) = densities.remove("AiUsage")
    {
        for (_, id) in ai_providers::WIDGETS {
            densities.insert(id.to_owned(), density.clone());
        }
    }
    if let Some(profiles) = map.get_mut("Profiles").and_then(Value::as_array_mut) {
        for profile in profiles.iter_mut().filter_map(Value::as_object_mut) {
            expand_ai_usage_json_arrays(profile, &enabled, &all);
        }
    }
    // The provider bits were only migration input; the per-provider widget IDs now
    // carry the state, so the retired key does not survive normalization.
    map.remove("AiUsageProviders");
}

pub fn migrate_stats_meters(map: &mut Map<String, Value>) {
    let replaced = match map.get("StatsMeters") {
        Some(Value::Number(number)) => number
            .as_u64()
            .filter(|bits| bits & !stats_meters::ALL != 0)
            .map(|bits| Value::from(bits & stats_meters::ALL)),
        Some(Value::String(text)) => {
            let kept: Vec<&str> = text
                .split(',')
                .map(str::trim)
                .filter(|token| {
                    !token.eq_ignore_ascii_case("CpuTemperature")
                        && !token.eq_ignore_ascii_case("Battery")
                })
                .collect();
            let replacement = if kept.is_empty() {
                "None".to_owned()
            } else {
                kept.join(", ")
            };
            (replacement != *text).then(|| Value::String(replacement))
        }
        _ => None,
    };
    if let Some(value) = replaced {
        map.insert("StatsMeters".to_owned(), value);
    }
}

pub fn migrate_pinned_tray_icons(map: &mut Map<String, Value>) {
    let Some(items) = map.get_mut("PinnedTrayIcons").and_then(Value::as_array_mut) else {
        return;
    };
    let mut result = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    for item in items.iter() {
        let key = match item {
            Value::String(text) => Some(text.trim()),
            Value::Object(object) => object.get("Key").and_then(Value::as_str).map(str::trim),
            _ => None,
        };
        let Some(key) = key else { continue };
        if key.is_empty() || key.len() > MAX_PINNED_TRAY_KEY_LEN {
            continue;
        }
        if !seen.insert(key.to_ascii_lowercase()) || result.len() >= MAX_PINNED_TRAY_ICONS {
            continue;
        }
        result.push(Value::String(key.to_owned()));
    }
    *items = result;
}

/// Per-surface opacity keys whose typed fields (`menu_opacity` etc.) are the single
/// authority. These spellings are retired *as `extra` keys only*: the typed fields
/// serialize under the exact same PascalCase names, so raw-JSON normalization must
/// keep the typed spelling while canonicalization drops any `extra` copy.
pub const SURFACE_OPACITY_KEYS: [&str; 3] = ["MenuOpacity", "WidgetOpacity", "SettingsOpacity"];

/// Keys whose typed fields are the single authority (`weather_unit`,
/// `wireless_battery_listen_only`, `ignored_wireless_devices`, `ai_usage_ring`,
/// `worldclock_cities`).
/// Same retirement shape as [`SURFACE_OPACITY_KEYS`]: the canonical PascalCase
/// spelling *is* the typed field in raw JSON and must survive normalization,
/// while every other spelling (case/snake variants) is an `extra` copy that
/// used to shadow the typed field. Load copies a plausible variant value onto
/// the canonical key when the canonical key is absent, then drops the copies;
/// canonicalization drops any `extra` copy so it cannot round-trip.
/// `AiUsageRingOverrides` is deliberately absent: it is an `extra`-only
/// per-provider map and stays the authority for per-provider resolution.
pub const TYPED_AUTHORITY_KEYS: [&str; 10] = [
    "WeatherUnit",
    "WirelessBatteryListenOnly",
    "IgnoredWirelessDevices",
    "AiUsageRing",
    "WorldclockCities",
    "CryptoPinnedSymbol",
    "DayProgressChipMode",
    "WeekProgressChipMode",
    "MonthProgressChipMode",
    "YearProgressChipMode",
];

/// `extra` string-list keys behind the multi-instance chips (one dock chip
/// per configured pair/symbol/city/repo/user). Unlike the typed-authority
/// keys these have no typed field, the canonical PascalCase key itself is
/// the authority, but older files may carry them under case/snake variant
/// spellings (or as one comma-separated string), which the exact-key readers
/// miss. Load adopts the first plausible variant value onto the canonical
/// key and drops the copies, so a pre-multi-instance configuration keeps its
/// chips instead of silently reverting to the primary instance only.
pub const INSTANCE_LIST_KEYS: [&str; 7] = [
    "CurrencyExtraPairs",
    "CryptoWatchlist",
    "StockMarketExtraSymbols",
    "GitStatusExtraRepoPaths",
    "GitHubActivityExtraUsernames",
    "WeatherExtraCities",
    "PrayerExtraLocations",
];

/// Settings keys retired with their features: formerly typed fields that no runtime
/// code reads (`ShowMedia`, `SurfaceOpacity`, ...) and `extra` keys whose consumers
/// were removed. They are dropped during legacy-JSON normalization and widget-key
/// canonicalization, so old files keep loading (unknown keys are tolerated by serde)
/// without carrying the dead keys forward on the next save. `AiUsageProviders` is in
/// the list too, but only after the AiUsage migration has read its bits.
pub const RETIRED_SETTINGS_KEYS: [&str; 46] = [
    "ShowMedia",
    "ShowFocus",
    "ShowAudio",
    "ShowQuickSettings",
    "ShowWeather",
    "WheelVolumeEnabled",
    "AiUsageProviders",
    "SurfaceOpacity",
    "AgentMonitorEnabled",
    "AgentApprovalBanners",
    "SmartOcrEnabled",
    "QuickScreenshotEnabled",
    "TodoRemindersEnabled",
    "TodoIcalUrl",
    "TodoIcalPollMinutes",
    "ShelfEnabled",
    "ClipboardIgnoreSensitive",
    "OcrHotkey",
    "ScreenshotHotkey",
    "ClipboardHotkey",
    "enable_live_tray_host",
    "MenuOpacity",
    "WidgetOpacity",
    "SettingsOpacity",
    // Typed-authority keys (see `TYPED_AUTHORITY_KEYS`): retired as `extra` keys
    // only; the canonical spelling is the typed field itself.
    "WeatherUnit",
    "WirelessBatteryListenOnly",
    "IgnoredWirelessDevices",
    "AiUsageRing",
    "WorldclockCities",
    "DayProgressChipMode",
    "WeekProgressChipMode",
    "MonthProgressChipMode",
    "YearProgressChipMode",
    // `full_width` bool/alias retired in favour of `DockWidthMode::Fill` (migrated on load).
    "FullWidth",
    "Layout",
    // Application icon packs were removed; native Windows/app icons are always used.
    "ThemeApplicationIcons",
    // Retired-widget settings whose typed fields were removed with the widgets
    // themselves (`uptime_urls`, `finance_monthly_goal_usd`, `shopify_store_domain`).
    // Both spellings are listed because files written by this build use PascalCase
    // while hand-edited or third-party files may use snake_case.
    "UptimeUrls",
    "uptime_urls",
    "FinanceMonthlyGoalUsd",
    "finance_monthly_goal_usd",
    "ShopifyStoreDomain",
    "shopify_store_domain",
    "CalendarIcsPath",
    "calendar_ics_path",
    "CalendarShowAllDay",
    "calendar_show_all_day",
];

/// True when `candidate` is a non-canonical spelling of `canonical` (case
/// variant or snake_case), which serde routes to `extra` instead of the typed
/// field. Despite the historical name (it first served the surface-opacity
/// keys), the comparison is generic over any key pair.
pub fn is_surface_opacity_variant(candidate: &str, canonical: &str) -> bool {
    fn normalized(key: &str) -> String {
        key.chars()
            .filter(|c| *c != '_')
            .flat_map(char::to_lowercase)
            .collect()
    }
    normalized(candidate) == normalized(canonical)
}

/// First finite numeric value stored under `key` (or a non-canonical spelling of
/// it) in an `extra` map.
pub fn extra_opacity_value(extra: &Map<String, Value>, key: &str) -> Option<f64> {
    extra
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .or_else(|| {
            extra
                .keys()
                .find(|candidate| is_surface_opacity_variant(candidate, key))
                .and_then(|candidate| extra.get(candidate))
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
        })
}

/// First value stored under `key` (or a non-canonical spelling of it) in an
/// `extra` map.
pub fn extra_variant_value(extra: &Map<String, Value>, key: &str) -> Option<Value> {
    extra.get(key).cloned().or_else(|| {
        extra
            .keys()
            .find(|candidate| is_surface_opacity_variant(candidate, key))
            .and_then(|candidate| extra.get(candidate))
            .cloned()
    })
}

/// Converts a legacy string-list value (JSON array of strings, or one
/// comma-separated string from older files) to its array form, or `None`
/// when the value cannot represent a string list.
fn string_list_value(value: &Value) -> Option<Value> {
    match value {
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .filter_map(|item| item.as_str().map(|s| Value::String(s.to_owned())))
                .collect(),
        )),
        Value::String(text) => {
            let items: Vec<Value> = text
                .split(',')
                .map(str::trim)
                .filter(|token| !token.is_empty())
                .map(|token| Value::String(token.to_owned()))
                .collect();
            (!items.is_empty()).then(|| Value::Array(items))
        }
        _ => None,
    }
}

/// Adopts variant spellings of the [`INSTANCE_LIST_KEYS`] onto their canonical
/// `extra` keys in place: a canonical array always wins, a canonical
/// comma-string converts to an array, and an absent canonical key adopts the
/// first plausible variant value. Variant copies are dropped either way.
fn migrate_instance_lists(extra: &mut Map<String, Value>) {
    for key in INSTANCE_LIST_KEYS {
        let variants: Vec<String> = extra
            .keys()
            .filter(|candidate| *candidate != key && is_surface_opacity_variant(candidate, key))
            .cloned()
            .collect();
        if variants.is_empty() && !matches!(extra.get(key), Some(Value::String(_))) {
            continue;
        }
        if !matches!(extra.get(key), Some(Value::Array(_)))
            && let Some(list) = extra.get(key).and_then(string_list_value).or_else(|| {
                variants
                    .iter()
                    .find_map(|variant| extra.get(variant))
                    .and_then(string_list_value)
            })
        {
            extra.insert(key.to_owned(), list);
        }
        for variant in variants {
            extra.remove(&variant);
        }
    }
}

/// Canonicalizes a legacy `extra`-variant value of a typed-authority key to the
/// typed field's JSON form, or `None` when the value cannot represent the
/// field (the canonical typed key then wins, or the field default applies).
/// Spellings the old extra-first readers accepted (`"F"`, `"5h"`, ...) map onto
/// their canonical enum names so migrated files keep the effective behaviour.
fn typed_authority_value(key: &str, value: &Value) -> Option<Value> {
    match key {
        "WeatherUnit" => value.as_str().map(|unit| {
            Value::String(
                if unit.eq_ignore_ascii_case("fahrenheit")
                    || unit.eq_ignore_ascii_case("f")
                    || unit == "°F"
                {
                    "Fahrenheit"
                } else {
                    "Celsius"
                }
                .to_owned(),
            )
        }),
        "WirelessBatteryListenOnly" => value.as_bool().map(Value::Bool),
        "IgnoredWirelessDevices" | "WorldclockCities" => string_list_value(value),
        "AiUsageRing" => value.as_str().and_then(|ring| {
            let canonical = match ring.trim().to_ascii_lowercase().as_str() {
                "highest" => "Highest",
                "session" | "5h" | "1h" => "Session",
                "weekly" | "7d" | "30d" | "monthly" => "Weekly",
                _ => return None,
            };
            Some(Value::String(canonical.to_owned()))
        }),
        "CryptoPinnedSymbol" => value
            .as_str()
            .and_then(normalized_crypto_symbol)
            .map(Value::String),
        "DayProgressChipMode"
        | "WeekProgressChipMode"
        | "MonthProgressChipMode"
        | "YearProgressChipMode" => value
            .as_str()
            .and_then(PeriodProgressChipMode::parse)
            .map(|mode| Value::String(mode.as_str().to_owned())),
        _ => None,
    }
}

/// Applies `DockSettingsStore` legacy rewrites to raw JSON before deserialization.
/// Unknown future keys are left untouched.
pub fn normalize_legacy_json(raw: &str) -> String {
    normalize_legacy_value(raw).map_or_else(|| raw.to_owned(), |value| value.to_string())
}

/// The `Value` form of [`normalize_legacy_json`]: `None` when the input is not a
/// JSON object, in which case callers keep the original text so the
/// deserializer reports the real error.
fn normalize_legacy_value(raw: &str) -> Option<Value> {
    let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(raw) else {
        return None;
    };

    // Files saved by this port carry both the Rust key and the reference alias for the same value.
    dedupe_written_aliases(&mut root);

    // Retired `full_width` bool: `FullWidth:true` or the reference `Layout:"FullWidth"`
    // spelling (dedupe above already let the reference spelling win) now means
    // `DockWidthMode::Fill`, the single authority for full-width behaviour. An
    // explicit non-Fill `DockWidthMode` written alongside a legacy `false` is left
    // untouched; a legacy `true` was only reachable in Auto mode, so it wins here.
    let legacy_full_width = matches!(root.get("FullWidth"), Some(Value::Bool(true)))
        || matches!(root.get("Layout"), Some(Value::Bool(true)))
        || root
            .get("Layout")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("FullWidth"));
    if legacy_full_width {
        root.insert("DockWidthMode".to_owned(), Value::String("Fill".to_owned()));
    }

    // v0.2.x bottom gap: DockBottomGap -> DockBottomGapPixels.
    if !root.contains_key("DockBottomGapPixels")
        && let Some(gap) = root
            .get("DockBottomGap")
            .and_then(Value::as_i64)
            .filter(|gap| (0..=200).contains(gap))
    {
        root.insert("DockBottomGapPixels".to_owned(), Value::from(gap));
        root.remove("DockBottomGap");
    }

    // Fresh empty configs (`{}`) use `Attached`; existing non-empty configs
    // omitting `DynamicIslandStyle` fall back via serde to legacy `Notch`.
    if root.is_empty() {
        root.insert(
            "DynamicIslandStyle".to_owned(),
            Value::String("Attached".to_owned()),
        );
    }

    migrate_widget_lists(&mut root);
    // Sanitize first so the AiUsage migration reads only live provider bits/names.
    sanitize_ai_provider_flags(&mut root);
    migrate_ai_usage(&mut root);
    migrate_stats_meters(&mut root);

    // Retired SurfaceOpacity fed all four surfaces exactly once.
    if !root.contains_key("DockBackground")
        && let Some(opacity) = root
            .get("SurfaceOpacity")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && (0.6..=1.0).contains(value))
    {
        for key in [
            "DockOpacity",
            "MenuOpacity",
            "WidgetOpacity",
            "SettingsOpacity",
        ] {
            root.insert(key.to_owned(), Value::from(opacity));
        }
    }

    // Legacy per-surface opacity could also arrive under non-canonical spellings
    // (snake_case / case variants), which serde routes to `extra` instead of the
    // typed fields. Copy a finite value onto the canonical typed key when that
    // key is absent, then drop every variant spelling.
    for key in SURFACE_OPACITY_KEYS {
        let variants: Vec<String> = root
            .keys()
            .filter(|candidate| *candidate != key && is_surface_opacity_variant(candidate, key))
            .cloned()
            .collect();
        if !root.contains_key(key)
            && let Some(opacity) = variants
                .iter()
                .find_map(|variant| root.get(variant))
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
        {
            root.insert(key.to_owned(), Value::from(opacity));
        }
        for variant in variants {
            root.remove(&variant);
        }
    }

    // Typed-authority keys could also arrive under non-canonical spellings
    // (snake_case / case variants), which serde routes to `extra` where they
    // shadowed the typed field. Copy a plausible value onto the canonical
    // typed key when that key is absent (an explicit canonical value always
    // wins), then drop every variant spelling.
    for key in TYPED_AUTHORITY_KEYS {
        let variants: Vec<String> = root
            .keys()
            .filter(|candidate| *candidate != key && is_surface_opacity_variant(candidate, key))
            .cloned()
            .collect();
        if !root.contains_key(key)
            && let Some(value) = variants
                .iter()
                .filter_map(|variant| root.get(variant))
                .find_map(|value| typed_authority_value(key, value))
        {
            root.insert(key.to_owned(), value);
        }
        for variant in variants {
            root.remove(&variant);
        }
    }

    // Multi-instance finance lists could arrive under non-canonical spellings
    // (or as one comma-separated string); adopt a plausible value onto the
    // canonical key readers actually look up, then drop the copies.
    migrate_instance_lists(&mut root);

    // The Google client id is an `extra` key like `EmailClientId`; a legacy
    // file may carry it under a case/snake variant spelling that the exact-key
    // reader misses. Adopt the first plausible variant onto the canonical key
    // and drop the copies (mirrors the typed-authority adoption above).
    {
        let key = "GoogleClientId";
        let variants: Vec<String> = root
            .keys()
            .filter(|candidate| *candidate != key && is_surface_opacity_variant(candidate, key))
            .cloned()
            .collect();
        if !root.contains_key(key)
            && let Some(value) = variants
                .iter()
                .filter_map(|variant| root.get(variant))
                .filter_map(Value::as_str)
                .find_map(normalized_google_client_id)
        {
            root.insert(key.to_owned(), Value::String(value));
        }
        for variant in variants {
            root.remove(&variant);
        }
    }

    // DockIconPaddingX/Y briefly replaced the single horizontal-only padding.
    if let Some(padding) = root
        .get("DockIconPaddingX")
        .and_then(Value::as_i64)
        .map(|value| value.clamp(i64::from(MIN_ICON_PADDING), i64::from(MAX_ICON_PADDING)) as i32)
    {
        root.insert("DockIconPadding".to_owned(), Value::from(padding));
        root.remove("DockIconPaddingX");
    }
    root.remove("DockIconPaddingY");

    // Drop retired fields/keys (after the migrations above have read what they need).
    // The surface-opacity and typed-authority spellings are retired as `extra`
    // keys only; in raw JSON they are the typed fields themselves and must
    // survive normalization.
    for key in RETIRED_SETTINGS_KEYS {
        if !SURFACE_OPACITY_KEYS.contains(&key) && !TYPED_AUTHORITY_KEYS.contains(&key) {
            root.remove(key);
        }
    }

    migrate_pinned_tray_icons(&mut root);

    Some(serde_json::Value::Object(root))
}

pub fn replace_ai_usage_in(list: &mut Vec<String>, replacement: &[String]) {
    if !list.iter().any(|id| id.eq_ignore_ascii_case("AiUsage")) {
        return;
    }
    let mut next = Vec::new();
    for id in list.iter() {
        if id.eq_ignore_ascii_case("AiUsage") {
            next.extend(replacement.iter().cloned());
        } else {
            next.push(id.clone());
        }
    }
    *list = next;
}

pub fn normalize_dedup(list: &mut Vec<String>, canonicalize: fn(&str) -> String) {
    let mut seen = BTreeSet::new();
    let mut next = Vec::with_capacity(list.len());
    for item in list.drain(..) {
        let canonical = canonicalize(&item);
        if seen.insert(ordinal_ignore_case_key(&canonical)) {
            next.push(canonical);
        }
    }
    *list = next;
}

/// Canonicalizes saved widget IDs and drops case-insensitive duplicates, matching the reference
/// `Distinct(StringComparer.OrdinalIgnoreCase)` on widget lists.
pub fn normalize_widget_ids(list: &mut Vec<String>) {
    normalize_dedup(list, canonical_widget_setting_id);
}

/// Repairs `enabled ⊆ installed` by deriving installed from enabled, mirroring reference
/// `DockProfileService.MergeInstalledWidgets`. Rejecting the whole settings file for this one
/// legacy inconsistency destroyed every other preference; a union preserves them all.
pub fn repair_widget_lists(enabled: &mut Vec<String>, installed: &mut Vec<String>) {
    normalize_widget_ids(enabled);
    normalize_widget_ids(installed);
    for id in enabled.iter() {
        if !installed.iter().any(|w| w.eq_ignore_ascii_case(id)) {
            installed.push(id.clone());
        }
    }
}

/// Same as `normalize_widget_ids` for free-form order lists: `widget:clock` and
/// `Widget:Clock` both become `widget:Clock`, with no case-insensitive duplicates.
pub fn normalize_widget_tokens(list: &mut Vec<String>) {
    normalize_dedup(list, canonicalize_widget_token);
}

/// Applies canonical keys first so a freshly inserted alias key (e.g. `"stats"` written on top
/// of a loaded `"SystemStats"` entry) overwrites the stale value deterministically.
pub fn sorted_canonical_entries<V>(
    entries: impl IntoIterator<Item = (String, V)>,
) -> Vec<(String, V)> {
    let mut previous: Vec<_> = entries.into_iter().collect();
    previous.sort_by(|a, b| {
        let a_canon = canonical_widget_setting_id(&a.0) == a.0;
        let b_canon = canonical_widget_setting_id(&b.0) == b.0;
        b_canon.cmp(&a_canon).then_with(|| a.0.cmp(&b.0))
    });
    previous
        .into_iter()
        .map(|(key, value)| (canonical_widget_setting_id(&key), value))
        .collect()
}

pub fn canonicalize_density_map(map: &mut BTreeMap<String, WidgetDensityMode>) {
    for (canonical, value) in sorted_canonical_entries(std::mem::take(map)) {
        map.insert(canonical, value);
    }
}

pub fn canonicalize_placements<S: BuildHasher + Default>(map: &mut HashMap<String, String, S>) {
    for (canonical, value) in sorted_canonical_entries(std::mem::take(map)) {
        map.insert(canonical, value);
    }
}

/// Island order values are widget IDs (not free-form tokens): normalize them with the same
/// canonicalizer as every other widget list. Monitor keys are device names and stay untouched.
pub fn canonicalize_island_orders<S: BuildHasher + Default>(
    map: &mut HashMap<String, Vec<String>, S>,
) {
    let previous = std::mem::take(map);
    for (monitor, mut ids) in previous {
        normalize_widget_ids(&mut ids);
        map.entry(monitor).or_insert(ids);
    }
}

pub fn strip_retired_lists(
    enabled: &mut Vec<String>,
    installed: &mut Vec<String>,
    widget_order: &mut Vec<String>,
    dock_item_order: &mut Vec<String>,
) {
    enabled.retain(|id| !is_retired_list_widget(id));
    installed.retain(|id| !is_retired_list_widget(id));
    widget_order.retain(|id| !is_retired_list_widget(id));
    dock_item_order.retain(|id| !is_retired_dock_item(id));
}

pub fn expand_ai_usage_lists(
    enabled_list: &mut Vec<String>,
    installed: &mut Vec<String>,
    widget_order: &mut Vec<String>,
    dock_item_order: &mut Vec<String>,
    enabled: &[String],
    all_ids: &[String],
) {
    replace_ai_usage_in(enabled_list, enabled);
    replace_ai_usage_in(installed, all_ids);
    replace_ai_usage_in(widget_order, all_ids);
    let mut next = Vec::with_capacity(dock_item_order.len());
    for id in dock_item_order.iter() {
        if id.eq_ignore_ascii_case("widget:AiUsage") {
            next.extend(all_ids.iter().map(|w| format!("widget:{w}")));
        } else {
            next.push(id.clone());
        }
    }
    *dock_item_order = next;
}

impl DockSettings {
    /// Normalizes every widget-keyed collection to the IDs reference validates, so a
    /// settings.json written by either build uses the same spellings. Called on
    /// load (repair) and on save (before serialization).
    pub fn canonicalize_widget_keys(&mut self) {
        repair_widget_lists(&mut self.enabled_widgets, &mut self.installed_widgets);
        normalize_widget_ids(&mut self.widget_order);
        normalize_widget_tokens(&mut self.dock_item_order);
        canonicalize_density_map(&mut self.widget_density_overrides);
        canonicalize_placements(&mut self.dynamic_island_placements);
        canonicalize_island_orders(&mut self.dynamic_island_widget_orders);
        self.personalization.normalize();
        for profile in &mut self.profiles {
            repair_widget_lists(&mut profile.enabled_widgets, &mut profile.installed_widgets);
            normalize_widget_ids(&mut profile.widget_order);
            normalize_widget_tokens(&mut profile.dock_item_order);
        }
        // Drop retired fields/keys so they cannot round-trip through `extra`.
        for key in RETIRED_SETTINGS_KEYS {
            self.extra.remove(key);
            for profile in &mut self.profiles {
                profile.extra.remove(key);
            }
        }
        // Non-canonical surface-opacity and typed-authority spellings are
        // `extra`-only too; the typed fields (which share the canonical
        // spelling) are the sole authority.
        self.extra.retain(|key, _| {
            !SURFACE_OPACITY_KEYS
                .iter()
                .chain(TYPED_AUTHORITY_KEYS.iter())
                .any(|canonical| is_surface_opacity_variant(key, canonical))
        });
    }

    /// Migrates the 19 pruned/merged widget-specific appearance options to their
    /// nearest surviving alternative. Idempotent and safe for both direct JSON
    /// loads and `.otbackup` imports because both route through `parse_settings_json`.
    fn migrate_pruned_widget_appearances(&mut self) {
        if self.storage_appearance == StorageAppearance::CompactBadge {
            self.storage_appearance = StorageAppearance::DriveBar;
        }
        if matches!(
            self.power_mode_appearance,
            PowerModeAppearance::AccentCapsule
                | PowerModeAppearance::SegmentedTier
                | PowerModeAppearance::IconOnly
                | PowerModeAppearance::StepBars
                | PowerModeAppearance::DualStack
        ) {
            self.power_mode_appearance = PowerModeAppearance::GaugeLabel;
        }
        if matches!(
            self.wireless_battery_appearance,
            WirelessBatteryAppearance::Ring
        ) {
            self.wireless_battery_appearance = WirelessBatteryAppearance::RingPercent;
        }
        if self.wireless_battery_appearance == WirelessBatteryAppearance::FilledCapsule {
            self.wireless_battery_appearance = WirelessBatteryAppearance::CompactColumns;
        }
        if matches!(
            self.net_speed_appearance,
            NetSpeedAppearance::SingleFocus | NetSpeedAppearance::FilledCapsule
        ) {
            self.net_speed_appearance = NetSpeedAppearance::DirectionBars;
        }
        if self.opencode_appearance == OpenCodeAppearance::Capsules {
            self.opencode_appearance = OpenCodeAppearance::Bars;
        }
        if self.weather_appearance == WeatherAppearance::Pill {
            self.weather_appearance = WeatherAppearance::Original;
        }

        for id in [
            "AiUsageDeepSeek",
            "AiUsageKimi",
            "AiUsageOllama",
            "AiUsageOpenRouter",
        ] {
            if let Some(style) = self.ai_widget_styles.get_mut(id)
                && style.appearance == AiChipAppearance::Split
            {
                style.appearance = AiChipAppearance::Headline;
            }
        }
        for id in ["AiUsageClaude", "AiUsageCodex"] {
            if let Some(style) = self.ai_widget_styles.get_mut(id)
                && style.appearance == AiChipAppearance::Capsules
            {
                style.appearance = AiChipAppearance::Focus;
            }
        }
        for id in ["AiUsageCopilot", "AiUsageCursor"] {
            if let Some(style) = self.ai_widget_styles.get_mut(id)
                && style.appearance == AiChipAppearance::Capsules
            {
                style.appearance = AiChipAppearance::Original;
            }
        }

        if self.chip_looks.is_empty() {
            return;
        }
        let mut remove_keys = Vec::new();
        for (stored_key, look) in &mut self.chip_looks {
            let base = stored_key
                .split_once(':')
                .or_else(|| stored_key.split_once('@'))
                .map_or(stored_key.as_str(), |(prefix, _)| prefix);
            match (base, *look) {
                (
                    "Email" | "ClipboardHistory" | "FileDrop" | "QuickNotes" | "StickyNotes"
                    | "Todo",
                    ChipLook::Stripe,
                ) => {
                    *look = ChipLook::Badge;
                }
                (
                    "DevSupabase" | "QuickNotes" | "StickyNotes" | "FileDrop" | "Email",
                    ChipLook::Capsule,
                ) => {
                    *look = ChipLook::Badge;
                }
                (
                    "WorldClock",
                    ChipLook::City
                    | ChipLook::UtcBadge
                    | ChipLook::Stacked
                    | ChipLook::DayNight
                    | ChipLook::Minimal,
                ) => {
                    remove_keys.push(stored_key.clone());
                }
                (
                    "QuickSettings",
                    ChipLook::Active
                    | ChipLook::Dot
                    | ChipLook::Count
                    | ChipLook::Joined
                    | ChipLook::Labels,
                ) => {
                    remove_keys.push(stored_key.clone());
                }
                ("Screenshot", ChipLook::Labels | ChipLook::Single | ChipLook::Split) => {
                    remove_keys.push(stored_key.clone());
                }
                ("DevGitHubOverview", ChipLook::Minimal) => {
                    remove_keys.push(stored_key.clone());
                }
                ("SocialKick" | "SocialTwitch", ChipLook::Original) => {
                    remove_keys.push(stored_key.clone());
                }
                _ => {}
            }
        }
        for key in remove_keys {
            self.chip_looks.remove(&key);
        }
    }

    /// Re-applies the legacy migrations to already-deserialized settings (no raw JSON needed).
    pub fn migrate_legacy(&mut self) {
        self.normalize_period_progress_fields();
        self.migrate_pruned_widget_appearances();
        // The onboarding flow has been removed, so discard its persisted progress when an
        // older settings file is loaded instead of carrying it forward as an unknown key.
        self.extra.remove("OpenTaskbarGettingStarted");

        let mentioned = |needle: &str| {
            let widget_token = format!("widget:{needle}");
            self.enabled_widgets
                .iter()
                .chain(self.installed_widgets.iter())
                .chain(self.widget_order.iter())
                .any(|id| id.eq_ignore_ascii_case(needle) || id.eq_ignore_ascii_case(&widget_token))
                || self
                    .dock_item_order
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&widget_token))
        };
        let enabled_in = |needle: &str| {
            self.enabled_widgets
                .iter()
                .any(|id| id.eq_ignore_ascii_case(needle))
        };
        let legacy = [
            (mentioned("Search"), enabled_in("Search")),
            (mentioned("Desktops"), enabled_in("Desktops")),
            (mentioned("Tray"), enabled_in("Tray")),
        ];

        strip_retired_lists(
            &mut self.enabled_widgets,
            &mut self.installed_widgets,
            &mut self.widget_order,
            &mut self.dock_item_order,
        );
        self.widget_density_overrides
            .retain(|id, _| !is_retired_list_widget(id));
        self.dynamic_island_placements
            .retain(|id, _| !is_retired_list_widget(id));
        for order in self.dynamic_island_widget_orders.values_mut() {
            order.retain(|id| !is_retired_list_widget(id));
        }
        if let Some(value) = self.extra.get_mut("DynamicIslandPlacements") {
            filter_object_keys(value, |key| !is_retired_list_widget(key));
        }
        if let Some(value) = self.extra.get_mut("DynamicIslandWidgetOrders")
            && let Some(orders) = value.as_object_mut()
        {
            for list in orders.values_mut() {
                map_string_array(list, |id| {
                    if is_retired_list_widget(id) {
                        Vec::new()
                    } else {
                        vec![id.to_owned()]
                    }
                });
            }
        }
        for profile in &mut self.profiles {
            strip_retired_lists(
                &mut profile.enabled_widgets,
                &mut profile.installed_widgets,
                &mut profile.widget_order,
                &mut profile.dock_item_order,
            );
            // A snapshot's finance lists ride in `extra` and extend the live
            // settings on profile apply, so migrate their spellings here too.
            migrate_instance_lists(&mut profile.extra);
        }
        if legacy[0].0 {
            self.show_search_button = legacy[0].1;
        }
        if legacy[1].0 {
            self.show_task_view_button = legacy[1].1;
        }
        if legacy[2].0 {
            self.show_tray_button = legacy[2].1;
        }

        // AiUsage -> one widget per provider.
        let has_ai_usage = self
            .enabled_widgets
            .iter()
            .chain(self.installed_widgets.iter())
            .chain(self.widget_order.iter())
            .chain(self.dock_item_order.iter())
            .any(|id| {
                id.eq_ignore_ascii_case("AiUsage") || id.eq_ignore_ascii_case("widget:AiUsage")
            })
            || self.widget_density_overrides.contains_key("AiUsage");
        if has_ai_usage {
            // The retired typed field is gone; an already-deserialized legacy value
            // survives only as an `extra` entry, which canonicalization drops below.
            let bits = ai_bits(&self.extra);
            let enabled: Vec<String> = ai_providers::WIDGETS
                .iter()
                .filter(|(bit, _)| bits & *bit != 0)
                .map(|(_, id)| (*id).to_owned())
                .collect();
            let all_ids: Vec<String> = ai_providers::WIDGETS
                .iter()
                .map(|(_, id)| (*id).to_owned())
                .collect();
            expand_ai_usage_lists(
                &mut self.enabled_widgets,
                &mut self.installed_widgets,
                &mut self.widget_order,
                &mut self.dock_item_order,
                &enabled,
                &all_ids,
            );
            if let Some(density) = self.widget_density_overrides.remove("AiUsage") {
                for (_, id) in ai_providers::WIDGETS {
                    self.widget_density_overrides.insert(id.to_owned(), density);
                }
            }
            for profile in &mut self.profiles {
                expand_ai_usage_lists(
                    &mut profile.enabled_widgets,
                    &mut profile.installed_widgets,
                    &mut profile.widget_order,
                    &mut profile.dock_item_order,
                    &enabled,
                    &all_ids,
                );
            }
        }

        // Legacy `extra` surface-opacity spellings feed the typed fields only
        // when the typed value itself is unusable; canonicalization below then
        // drops the `extra` copies so the typed fields stay the sole authority.
        if !self.menu_opacity.is_finite()
            && let Some(value) = extra_opacity_value(&self.extra, "MenuOpacity")
        {
            self.menu_opacity = value;
        }
        if !self.widget_opacity.is_finite()
            && let Some(value) = extra_opacity_value(&self.extra, "WidgetOpacity")
        {
            self.widget_opacity = value;
        }
        if !self.settings_opacity.is_finite()
            && let Some(value) = extra_opacity_value(&self.extra, "SettingsOpacity")
        {
            self.settings_opacity = value;
        }

        // Legacy `extra` spellings of the typed-authority keys feed the typed
        // fields only when the typed value still equals its default (post-serde
        // an absent key is indistinguishable from an explicit default); a
        // non-default typed value wins. Canonicalization below then drops the
        // `extra` copies so the typed fields stay the sole authority. This
        // mirrors the raw-JSON migration in `normalize_legacy_json` for files
        // that reached this struct without it (plain serde callers).
        if self.weather_unit == TemperatureUnit::Celsius
            && let Some(value) = extra_variant_value(&self.extra, "WeatherUnit")
            && let Some(Value::String(unit)) = typed_authority_value("WeatherUnit", &value)
            && unit == "Fahrenheit"
        {
            self.weather_unit = TemperatureUnit::Fahrenheit;
        }
        if self.weather_unit == TemperatureUnit::Unknown
            && let Some(value) = extra_variant_value(&self.extra, "WeatherUnit")
            && let Some(Value::String(unit)) = typed_authority_value("WeatherUnit", &value)
            && unit == "Celsius"
        {
            self.weather_unit = TemperatureUnit::Celsius;
        }
        if !self.wireless_battery_listen_only
            && let Some(value) = extra_variant_value(&self.extra, "WirelessBatteryListenOnly")
            && let Some(Value::Bool(true)) =
                typed_authority_value("WirelessBatteryListenOnly", &value)
        {
            self.wireless_battery_listen_only = true;
        }
        if self.ignored_wireless_devices.is_empty()
            && let Some(value) = extra_variant_value(&self.extra, "IgnoredWirelessDevices")
            && let Some(Value::Array(devices)) =
                typed_authority_value("IgnoredWirelessDevices", &value)
            && !devices.is_empty()
        {
            self.ignored_wireless_devices = devices
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        if self.ai_usage_ring == AiUsageRing::Highest
            && let Some(value) = extra_variant_value(&self.extra, "AiUsageRing")
            && let Some(Value::String(ring)) = typed_authority_value("AiUsageRing", &value)
        {
            match ring.as_str() {
                "Session" => self.ai_usage_ring = AiUsageRing::Session,
                "Weekly" => self.ai_usage_ring = AiUsageRing::Weekly,
                _ => {}
            }
        }
        // World Clock cities picked under a variant spelling landed in `extra`
        // instead of the typed field; adopt them (over the empty default only)
        // so the per-city chips expand without re-picking the watchlist.
        // Canonicalization below drops the `extra` copies.
        if self.worldclock_cities.is_empty()
            && let Some(value) = extra_variant_value(&self.extra, "WorldclockCities")
            && let Some(Value::Array(cities)) = typed_authority_value("WorldclockCities", &value)
            && !cities.is_empty()
        {
            self.worldclock_cities = cities
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        if self.crypto_pinned_symbol.is_empty()
            && let Some(value) = extra_variant_value(&self.extra, "CryptoPinnedSymbol")
            && let Some(Value::String(symbol)) = typed_authority_value("CryptoPinnedSymbol", &value)
        {
            self.crypto_pinned_symbol = symbol;
        }
        // Multi-instance finance lists under variant spellings (or as one
        // comma-separated string) adopt onto their canonical `extra` keys.
        migrate_instance_lists(&mut self.extra);
        // Weather/Prayer extras: rewrite through the setters so entries equal
        // to the primary, duplicates and over-cap entries are pruned on load.
        let weather_extras = self.weather_extra_cities();
        self.set_weather_extra_cities(&weather_extras);
        let prayer_extras = self.prayer_extra_locations();
        self.set_prayer_extra_locations(&prayer_extras);

        // A `GoogleClientId` stored under a variant spelling landed in `extra`
        // beside (or instead of) the canonical key; adopt the first plausible
        // value onto the canonical key so the exact-key reader finds it.
        if self.extra_str("GoogleClientId").is_none()
            && let Some(value) = extra_variant_value(&self.extra, "GoogleClientId")
            && let Some(client_id) = value.as_str().and_then(normalized_google_client_id)
        {
            self.set_extra_string("GoogleClientId", client_id);
        }

        // Retired `full_width` (bool `FullWidth` or reference `Layout` spelling) was
        // deserialized into `extra` once the typed field was removed; a legacy `true`
        // now means `DockWidthMode::Fill`. Canonicalization below drops both keys.
        let legacy_full_width = matches!(self.extra.get("FullWidth"), Some(Value::Bool(true)))
            || matches!(self.extra.get("Layout"), Some(Value::Bool(true)))
            || self
                .extra
                .get("Layout")
                .and_then(Value::as_str)
                .is_some_and(|value| value.eq_ignore_ascii_case("FullWidth"));
        if legacy_full_width {
            self.dock_width_mode = DockWidthMode::Fill;
        }

        // reference treats an absent InstalledWidgets list as "exactly the enabled widgets" and merges
        // enabled IDs into it when applying a profile. Older port builds wrote only the enabled
        // list (and snake_case IDs), leaving files that `Validate()` rejected wholesale. Repair
        // the invariant here instead of resetting every setting to defaults.
        self.canonicalize_widget_keys();

        // Tray pins: trim, drop invalid/duplicate keys, cap at the reference limit.
        let mut seen = BTreeSet::new();
        self.user_pinned_background_apps.retain(|key| {
            let trimmed = key.trim();
            !trimmed.is_empty()
                && trimmed.len() <= MAX_PINNED_TRAY_KEY_LEN
                && seen.insert(trimmed.to_ascii_lowercase())
        });
        self.user_pinned_background_apps
            .truncate(MAX_PINNED_TRAY_ICONS);

        // App groups: trim/drop blank or duplicate members, drop memberless
        // groups and fill in a missing id (existing ids are layout tokens).
        self.normalize_app_groups();
        normalize_app_icon_styles(&mut self.app_icon_styles);
    }
}

// ---- reference DockSettingsStore.IsValid() parity ----

/// Application data directory: `%LOCALAPPDATA%\OpenTaskbar` (shared with reference).
/// Kept here as a facade because every Rust consumer already calls this name.
pub fn app_data_dir() -> PathBuf {
    crate::paths::shared_app_data_dir()
}

pub fn settings_path() -> PathBuf {
    crate::paths::settings_path()
}

/// `FullBackupArchive.CurrentVersion`. Any other manifest version is unsupported.
pub const BACKUP_MANIFEST_VERSION: u64 = 1;

/// How many rejected-file backups are retained. Repeated loads of the same unreadable
/// file (the shell re-reads settings on flyouts) must not grow this without bound.
const MAX_INVALID_BACKUPS: usize = 5;

/// Upper bound on a settings (or local widget data) file read through
/// [`read_to_string_with_retry`]. Real documents stay far below this; the
/// cap stops a pathological file from being triple-copied in memory on
/// every load.
pub const MAX_SETTINGS_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Last rejected-file backup this process made, keyed by path and file identity
/// (length + modification time + content hash). Length and modification time alone
/// are not enough: a rewrite with the same length inside one filesystem timestamp
/// tick must still be backed up, so the content hash is part of the identity.
struct InvalidBackupMemo {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    hash: u64,
}

static INVALID_BACKUP_MEMO: std::sync::Mutex<Option<InvalidBackupMemo>> =
    std::sync::Mutex::new(None);

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    // FNV-1a 64: deterministic content identity for dedup, not a security hash.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn invalid_backup_entries(path: &Path) -> Vec<(SystemTime, PathBuf)> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(name) = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return Vec::new();
    };
    let prefix = format!("{name}.invalid-");
    let mut entries: Vec<(SystemTime, PathBuf)> = match fs::read_dir(parent) {
        Ok(read_dir) => read_dir
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
            .map(|entry| {
                let modified = entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(UNIX_EPOCH);
                (modified, entry.path())
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    // Oldest first (modification time, then name so identical stamps are stable).
    entries.sort();
    entries
}

fn prune_invalid_backups(path: &Path) {
    let mut entries = invalid_backup_entries(path);
    while entries.len() > MAX_INVALID_BACKUPS {
        let (_, oldest) = entries.remove(0);
        let _ = fs::remove_file(oldest);
    }
}

/// Backs up an unusable settings file without replacing the original, like reference
/// `DockSettingsStore.BackupInvalidSettingsFile`.
///
/// The same unreadable content is backed up only once: a process-local memo keyed by
/// the file's length, modification time and content hash short-circuits repeat loads,
/// and a content hash dedups a rewrite with identical bytes. At most [`MAX_INVALID_BACKUPS`] backups
/// are kept, so a permanently corrupt file cannot accumulate copies on every load.
/// Process-wide settings write lock.
///
/// Safe Mode runs with in-memory overrides (taskbar replacement off, widgets
/// off, built-in theme) that must never be written back to the user's file.
/// Every settings writer checks this flag, including backups of rejected
/// files, so a stray save from any dock code path fails with
/// `PermissionDenied` instead of silently persisting the overrides.
static SETTINGS_WRITES_BLOCKED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Blocks (`true`) or allows (`false`) settings writes for this process.
pub fn set_settings_writes_blocked(blocked: bool) {
    SETTINGS_WRITES_BLOCKED.store(blocked, std::sync::atomic::Ordering::SeqCst);
}

/// Whether settings writes are currently blocked in this process.
#[must_use]
pub fn settings_writes_blocked() -> bool {
    SETTINGS_WRITES_BLOCKED.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn backup_invalid_settings(path: &Path) {
    if settings_writes_blocked() {
        return;
    }
    let metadata = fs::metadata(path).ok();
    let len = metadata.as_ref().map_or(0, fs::Metadata::len);
    let modified = metadata.as_ref().and_then(|meta| meta.modified().ok());
    if len > MAX_SETTINGS_FILE_BYTES {
        // Never copy a pathological file just to back it up.
        return;
    }

    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let hash = fnv1a_hash(&bytes);
    if let Ok(memo) = INVALID_BACKUP_MEMO.lock()
        && let Some(memo) = memo.as_ref()
        && memo.path == path
        && memo.len == len
        && memo.modified == modified
        && memo.hash == hash
    {
        return;
    }
    let already_backed_up = invalid_backup_entries(path).iter().any(|(_, backup)| {
        fs::read(backup)
            .is_ok_and(|existing| existing.len() == bytes.len() && fnv1a_hash(&existing) == hash)
    });
    if !already_backed_up {
        // Millisecond resolution plus a sequence keeps two rejects in the same second
        // from overwriting each other's backup; `create_new` guards the cross-process
        // collision the sequence cannot see.
        let name = path.file_name().map_or_else(
            || "settings.json".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut wrote_backup = false;
        for _ in 0..16 {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let sequence = INVALID_BACKUP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let backup = path.with_file_name(format!("{name}.invalid-{stamp}-{sequence}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
            {
                Ok(mut file) => {
                    match write_invalid_backup_file(&mut file, &bytes) {
                        Ok(()) => {
                            wrote_backup = true;
                        }
                        Err(error) => {
                            drop(file);
                            let _ = fs::remove_file(&backup);
                            crate::log::warn(format!(
                                "Failed to write rejected-settings backup: {error}"
                            ));
                        }
                    }
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    crate::log::warn(format!(
                        "Failed to create rejected-settings backup: {error}"
                    ));
                    break;
                }
            }
        }
        if !wrote_backup {
            return;
        }
    }
    prune_invalid_backups(path);

    if let Ok(mut memo) = INVALID_BACKUP_MEMO.lock() {
        *memo = Some(InvalidBackupMemo {
            path: path.to_path_buf(),
            len,
            modified,
            hash,
        });
    }
}

fn write_invalid_backup_file(file: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()
}

/// Mirrors the `FullBackupArchive` manifest gate: `inspect_backup` must reject archives whose
/// `manifest.json` carries a `Version` other than 1 (reference rejects the v99 probe archive).
/// `None` means the entry is missing. reference deserializes the manifest case-insensitively.
pub fn backup_manifest_version_supported(manifest: Option<&[u8]>) -> bool {
    let Some(raw) = manifest else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        return false;
    };
    value
        .as_object()
        .and_then(|map| {
            map.iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("version"))
                .map(|(_, val)| val)
        })
        .and_then(Value::as_u64)
        == Some(BACKUP_MANIFEST_VERSION)
}

pub fn read_to_string_with_retry(path: &Path) -> io::Result<String> {
    #[cfg(windows)]
    {
        const BACKOFF_MS: [u64; 5] = [10, 20, 40, 80, 160];
        for delay_ms in BACKOFF_MS {
            match read_capped_to_string(path) {
                Ok(raw) => return Ok(raw),
                Err(err) if settings_read_is_transient(&err) => {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                Err(err) => return Err(err),
            }
        }
    }
    read_capped_to_string(path)
}

/// Sharing-violation errors a scanner, indexer or concurrent writer can cause
/// for a moment; a retry is worthwhile. Anything else is reported immediately.
#[cfg(windows)]
fn settings_read_is_transient(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied || matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

/// Reads a settings-sized file without a separate size check: at most
/// `MAX_SETTINGS_FILE_BYTES + 1` bytes are pulled in, so a pathological file is
/// rejected without being fully materialized (the previous pre-stat cost one
/// extra syscall per read and could still race a growing file).
fn read_capped_to_string(path: &Path) -> io::Result<String> {
    use std::io::Read;

    let file = fs::File::open(path)?;
    let mut raw = Vec::new();
    file.take(MAX_SETTINGS_FILE_BYTES + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_SETTINGS_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "settings file {} exceeds the {MAX_SETTINGS_FILE_BYTES}-byte read cap",
                path.display()
            ),
        ));
    }
    String::from_utf8(raw)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.utf8_error()))
}

/// Loads and validates settings from `path`, retrying transient Windows sharing violations.
/// Unlike [`load_from`], I/O, JSON parse, and validation failures return `Err` instead of
/// silently falling back to defaults.
pub fn try_load_from(path: &Path) -> io::Result<DockSettings> {
    let raw = read_to_string_with_retry(path)?;
    parse_settings_json(raw.as_bytes())
}

/// Runs the full settings loading pipeline (legacy migration, normalization,
/// clamping and validation) on raw `settings.json` bytes.
///
/// This is the single authority for interpreting a settings document: file
/// loads and backup imports must both go through it so a restored archive
/// cannot bypass migrations or bounds checks.
pub fn parse_settings_json(raw: &[u8]) -> io::Result<DockSettings> {
    if raw.len() as u64 > MAX_SETTINGS_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("settings document exceeds the {MAX_SETTINGS_FILE_BYTES}-byte read cap"),
        ));
    }
    let raw = std::str::from_utf8(raw).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unreadable settings ({error})"),
        )
    })?;
    let clean = raw.trim_start_matches('\u{feff}');
    // Deserialize straight from the normalized tree: the previous round trip
    // through a String re-serialized the whole document and parsed it again.
    let mut settings = match normalize_legacy_value(clean) {
        Some(value) => serde_json::from_value::<DockSettings>(value),
        // Not a JSON object: parse the original text so the error names the
        // real syntax problem at its original position.
        None => serde_json::from_str::<DockSettings>(clean),
    }
    .map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unreadable settings ({error})"),
        )
    })?;
    settings.migrate_legacy();
    settings.normalize_prayer_fields();
    settings.normalize_analytics_fields();
    settings.normalize_markets_fields();
    settings.normalize_crypto_fields();
    settings.normalize_period_progress_fields();
    // Icon animation numbers are clamped at the single loading boundary: even
    // a consumer that forgets `.sanitized()` cannot reopen the magnification
    // panic window (#653 MAG-002).
    settings.icon_animations = settings.icon_animations.sanitized();
    settings.dock_opacity = settings.dock_opacity.clamp(0.0, 1.0);
    settings.menu_opacity = settings.menu_opacity.clamp(0.0, 1.0);
    settings.widget_opacity = settings.widget_opacity.clamp(0.0, 1.0);
    settings.settings_opacity = settings.settings_opacity.clamp(0.0, 1.0);
    settings.dock_scale = settings
        .dock_scale
        .clamp(dock_metrics::MIN_DOCK_SCALE, dock_metrics::MAX_DOCK_SCALE);
    settings.dock_icon_scale = settings
        .dock_icon_scale
        .clamp(dock_metrics::MIN_ICON_SCALE, dock_metrics::MAX_ICON_SCALE);
    settings.dynamic_island_opacity = settings.dynamic_island_opacity.clamp(0.1, 1.0);
    settings.glass_blur_sigma = settings.glass_blur_sigma.clamp(0.0, 36.0);
    settings.glass_saturation = settings.glass_saturation.clamp(0.8, 2.0);
    settings.glass_edge_glow = settings.glass_edge_glow.clamp(0.0, 1.0);
    settings.island_gap_dips = settings.island_gap_dips.clamp(0, 200);
    settings.icon_container_opacity = settings.icon_container_opacity.clamp(0.0, 1.0);
    settings.glass_noise = settings.glass_noise.clamp(0.0, 1.0);
    settings.glass_readability = settings.glass_readability.clamp(0.0, 1.0);
    settings.weather_place = settings.weather_place.take().filter(WeatherPlace::is_valid);
    settings.ui_font_size = settings.ui_font_size.clamp(9.0, 24.0);
    let errors = settings.validate();
    if errors.is_empty() {
        Ok(settings)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid settings rejected ({errors:?})"),
        ))
    }
}

/// How an existing settings file was recovered when it could not be used.
///
/// A rejected file is only readable as defaults for the current session. Overwriting it
/// with those defaults would silently discard every setting (and the unknown `extra`
/// keys) the user still has on disk, so callers that persist settings must first back
/// the file up instead of replacing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnreadableSettings {
    /// The file exists but is not valid JSON.
    Corrupt,
    /// The file parsed but no longer satisfies the `validate()` contract.
    Invalid,
    /// The file exists but could not be read at all (lock, permissions, I/O).
    Unreadable,
}

impl UnreadableSettings {
    /// Reason suffix used for diagnostics and the Settings save banner.
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Corrupt => "corrupt",
            Self::Invalid => "invalid",
            Self::Unreadable => "unreadable",
        }
    }
}

/// Result of [`load_with_recovery`]: the settings to run with plus, when the file on disk
/// could not be used, the recovery state that protects it from being overwritten.
#[derive(Clone, Debug)]
pub struct LoadedSettings {
    pub settings: DockSettings,
    pub unreadable: Option<UnreadableSettings>,
}

/// Loads settings and reports whether the on-disk file was rejected.
///
/// `NotFound` is the normal first-run state and returns `unreadable = None`. Every other
/// failure falls back to defaults exactly like [`load_from`] but records why, so the
/// writer can back the original file up before it is replaced.
#[must_use]
pub fn load_with_recovery(path: &Path) -> LoadedSettings {
    match try_load_from(path) {
        Ok(settings) => LoadedSettings {
            settings,
            unreadable: None,
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => LoadedSettings {
            settings: DockSettings::default(),
            unreadable: None,
        },
        Err(err) if err.kind() == io::ErrorKind::InvalidData => {
            let corrupt = !err.to_string().starts_with("invalid settings rejected");
            crate::log::warn(format!(
                "settings: {err}; using defaults from {}",
                path.display()
            ));
            backup_invalid_settings(path);
            LoadedSettings {
                settings: DockSettings::default(),
                unreadable: Some(if corrupt {
                    UnreadableSettings::Corrupt
                } else {
                    UnreadableSettings::Invalid
                }),
            }
        }
        Err(err) => {
            crate::log::warn(format!(
                "settings: failed to read {} ({err}); using defaults",
                path.display()
            ));
            LoadedSettings {
                settings: DockSettings::default(),
                unreadable: Some(UnreadableSettings::Unreadable),
            }
        }
    }
}

/// Loads settings from `path`. Corrupt JSON and settings that fail the `IsValid()` rules both
/// fall back to defaults and leave a timestamped backup of the rejected file behind.
pub fn load_from(path: &Path) -> DockSettings {
    load_with_recovery(path).settings
}

/// Writes the six reference-facing alias keys next to their Rust canonical keys so a settings.json
/// produced by the port loses nothing when the reference build reads it. Profiles use `Widgets` as their
/// only alias in `DockProfile`.
pub fn write_settings_aliases(root: &mut Map<String, Value>, settings: &DockSettings) {
    for (key, val) in [
        ("EnabledWidgets", json!(settings.enabled_widgets)),
        ("Widgets", json!(settings.enabled_widgets)),
        ("ShowClockWidget", json!(settings.show_clock_widget)),
        ("ShowClock", json!(settings.show_clock_widget)),
        (
            "ShowSystemStatsWidget",
            json!(settings.show_system_stats_widget),
        ),
        ("ShowSystemStats", json!(settings.show_system_stats_widget)),
        ("FocusMode", json!(settings.focus_mode)),
        ("FocusModeEnabled", json!(settings.focus_mode)),
        (
            "UserPinnedBackgroundApps",
            json!(settings.user_pinned_background_apps),
        ),
        (
            "PinnedTrayIcons",
            json!(settings.user_pinned_background_apps),
        ),
        (
            "DynamicIslandEnabled",
            json!(settings.dynamic_island_enable),
        ),
    ] {
        root.insert(key.to_owned(), val);
    }

    if let Some(Value::Array(profiles)) = root.get_mut("Profiles") {
        for (entry, profile) in profiles.iter_mut().zip(settings.profiles.iter()) {
            if let Value::Object(object) = entry {
                object.insert("EnabledWidgets".to_owned(), json!(profile.enabled_widgets));
                object.insert("Widgets".to_owned(), json!(profile.enabled_widgets));
            }
        }
    }
}

pub static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
pub static INVALID_BACKUP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Unique temporary file name for one write. The reference build uses the same
/// `<file>.<guid>.tmp` scheme; a fixed `settings.json.tmp` would let two
/// processes race on the same file and corrupt the shared settings.json.
pub fn unique_settings_tmp(path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let salt = std::ptr::from_ref(&nanos) as usize as u64;
    let sequence = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut bytes = [0u8; 16];
    bytes[0..8].copy_from_slice(&nanos.to_le_bytes());
    bytes[8..12].copy_from_slice(&(std::process::id() as u32).to_le_bytes());
    bytes[12..16].copy_from_slice(&(sequence as u32 ^ salt as u32).to_le_bytes());
    // RFC 4122 version 4 / variant 10 layout; uniqueness matters more than CSPRNG quality here.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: Vec<String> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let guid = format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    );
    let name = path.file_name().map_or_else(
        || "settings.json".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{name}.{guid}.tmp"))
}

#[cfg(windows)]
pub fn is_transient_windows_lock_error(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32 | 33 | 1224))
}

#[cfg(windows)]
pub fn encode_wide_null(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
pub fn replace_file_with_retry(tmp: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_READONLY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW,
    };

    const BACKOFF_MS: [u64; 7] = [10, 20, 40, 80, 160, 250, 400];
    let tmp_wide = encode_wide_null(tmp);
    let target_wide = encode_wide_null(target);

    let mut last_err = None;
    for delay_ms in BACKOFF_MS
        .iter()
        .copied()
        .map(Some)
        .chain(std::iter::once(None))
    {
        // SAFETY: `target_wide` is a null-terminated UTF-16 path.
        unsafe {
            let attrs = GetFileAttributesW(target_wide.as_ptr());
            if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_READONLY) != 0 {
                let _ = SetFileAttributesW(target_wide.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY);
            }
        }

        // SAFETY: `tmp_wide` and `target_wide` are valid null-terminated UTF-16 paths.
        let moved = unsafe {
            MoveFileExW(
                tmp_wide.as_ptr(),
                target_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved != 0 {
            return Ok(());
        }

        let err = io::Error::last_os_error();
        if let Some(ms) = delay_ms
            && is_transient_windows_lock_error(&err)
        {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            last_err = Some(err);
            continue;
        }
        last_err = Some(err);
        break;
    }

    let _ = fs::remove_file(tmp);
    let err = last_err.unwrap_or_else(|| io::Error::other("unknown replace error"));
    Err(io::Error::new(
        err.kind(),
        format!("replace {} failed: {err}", target.display()),
    ))
}

#[cfg(not(windows))]
pub fn replace_file_with_retry(tmp: &Path, target: &Path) -> io::Result<()> {
    fs::rename(tmp, target)
}

// Keep the lock file separate from the settings file, whose inode is replaced
// on every save. All cooperating processes must lock the same persistent file.
pub fn lock_settings_write(path: &Path) -> io::Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "settings path has no file name",
        )
    })?;
    let mut lock_name = std::ffi::OsString::from(".");
    lock_name.push(name);
    lock_name.push(".lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_file_name(lock_name))?;
    lock.lock()?;
    Ok(lock)
}

pub fn write_settings_to(path: &Path, settings: &DockSettings) -> io::Result<()> {
    let _lock = lock_settings_write(path)?;
    write_settings_to_locked(path, settings)
}

/// Reads, edits and commits the latest settings under the same cross-process
/// lock as ordinary writes. Return `None` from the edit to leave the file alone.
pub fn update_settings(
    path: &Path,
    edit: impl FnOnce(io::Result<DockSettings>) -> io::Result<Option<DockSettings>>,
) -> io::Result<Option<DockSettings>> {
    let _lock = lock_settings_write(path)?;
    let latest = try_load_from(path);
    // No-op edits (a removal that matched nothing, an action that already was
    // in that state) return the snapshot they just read. Remember it so such a
    // save does not rewrite, fsync and replace the whole file for nothing. Any
    // difference - including non-canonical spellings the writer would repair -
    // still takes the full write path.
    let unchanged = latest.as_ref().ok().cloned();
    let Some(mut next) = edit(latest)? else {
        return Ok(None);
    };
    if unchanged.as_ref() == Some(&next) {
        return Ok(Some(next));
    }
    // Canonicalize the owned snapshot in place instead of cloning it again in
    // the writer; the caller gets back exactly what was persisted.
    next.canonicalize_widget_keys();
    next.normalize_app_groups();
    normalize_app_icon_styles(&mut next.app_icon_styles);
    write_canonical_settings_to_locked(path, &next)?;
    Ok(Some(next))
}

fn write_settings_to_locked(path: &Path, settings: &DockSettings) -> io::Result<()> {
    // Validate the data that will actually be written. Validating the caller's raw spellings
    // first rejected repairable IDs (`"stats"` vs `"SystemStats"`, lowercase island orders,
    // case variants of `custom:` IDs) even though canonicalization fixes them one line later.
    let mut canonical = settings.clone();
    canonical.canonicalize_widget_keys();
    canonical.normalize_app_groups();
    normalize_app_icon_styles(&mut canonical.app_icon_styles);
    write_canonical_settings_to_locked(path, &canonical)
}

fn write_canonical_settings_to_locked(path: &Path, canonical: &DockSettings) -> io::Result<()> {
    if settings_writes_blocked() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "settings writes are blocked for this session",
        ));
    }
    let errors = canonical.validate();
    if !errors.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid settings rejected ({errors:?})"),
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut value = serde_json::to_value(canonical)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Value::Object(root) = &mut value {
        write_settings_aliases(root, canonical);
    }
    let json = serde_json::to_string_pretty(&value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if json.len() as u64 > MAX_SETTINGS_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("settings document exceeds the {MAX_SETTINGS_FILE_BYTES}-byte write cap"),
        ));
    }

    let tmp = unique_settings_tmp(path);
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        drop(file);
        replace_file_with_retry(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Atomically writes settings to `path`, including the reference alias spellings of aliased keys.
/// Failures are logged instead of being silently swallowed by callers using `let _ = save_to(...)`.
pub fn save_to(path: &Path, settings: &DockSettings) -> std::io::Result<()> {
    write_settings_to(path, settings).inspect_err(|error| {
        crate::log::error(format!(
            "settings: failed to save {}: {error}",
            path.display()
        ));
    })
}

/// Writes settings only when the on-disk file is absent or still readable.
///
/// A session that ran on defaults because the file was rejected must not replace it:
/// the defaults would erase every stored preference and the unknown `extra` keys.
/// Use [`overwrite_rejected_settings`] for the explicit user decision to replace a
/// rejected file; that path keeps a backup first.
pub fn save_preserving_unreadable(path: &Path, settings: &DockSettings) -> std::io::Result<()> {
    if settings_writes_blocked() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "settings writes are blocked for this session",
        ));
    }
    // Check and write under the same lock: an unlocked check-then-write let a
    // concurrent writer swap in an unreadable file between the guard and the
    // write, which the guard then clobbered with the in-memory snapshot.
    let _lock = lock_settings_write(path)?;
    match try_load_from(path) {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "settings file is unreadable; refusing to overwrite it",
            ));
        }
    }
    write_settings_to_locked(path, settings)
}

/// Replaces a rejected settings file after copying it to a timestamped `*.replaced-*`
/// backup, for the explicit "discard the broken file and start clean" decision.
pub fn overwrite_rejected_settings(path: &Path, settings: &DockSettings) -> std::io::Result<()> {
    if settings_writes_blocked() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "settings writes are blocked for this session",
        ));
    }
    // Backup and replace under the write lock so the copied bytes are exactly
    // the file being superseded, never a concurrent writer's later state.
    let _lock = lock_settings_write(path)?;
    if path.exists() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let backup = path.with_file_name(format!("settings.json.replaced-{stamp}"));
        fs::copy(path, &backup)?;
    }
    write_settings_to_locked(path, settings)
}

/// Merges the edits made between `baseline` and `edited` onto a newer `latest`
/// on-disk state, so changes another process wrote after `baseline` are kept.
///
/// Several OpenTaskbar windows share one `settings.json` (dock, Settings, island).
/// Every writer keeps an in-memory snapshot; writing that snapshot wholesale loses
/// any edit another window persisted in between. Callers pass the snapshot they
/// loaded (`baseline`), their edited copy, and the freshly re-read file (`latest`).
/// Maps merge by key, so unrelated entries of the same object survive; scalars take
/// the edited value. String arrays merge three-way against `baseline` (see
/// `merge_string_array`), so an addition either side made survives and a deletion
/// either side made is honoured. Arrays of objects whose elements carry a
/// stable identity (`Profiles` by `Name`, `AppGroups` by `Id`/`Name`) merge
/// per element the same way (see `merge_object_array`); arrays without such
/// an identity still take the edited value wholesale.
pub fn merge_edited_settings(
    baseline: &DockSettings,
    edited: &DockSettings,
    latest: DockSettings,
) -> serde_json::Result<DockSettings> {
    if baseline == edited {
        return Ok(latest);
    }
    if *baseline == latest {
        return Ok(edited.clone());
    }

    fn apply_edits(baseline: &Value, edited: Value, latest: &mut Value) {
        if baseline == &edited {
            return;
        }
        match (baseline, edited, latest) {
            (Value::Object(baseline), Value::Object(edited), Value::Object(latest)) => {
                for key in baseline.keys().filter(|key| !edited.contains_key(*key)) {
                    if let (Some(Value::Object(old)), Some(Value::Object(current))) =
                        (baseline.get(key), latest.get_mut(key))
                    {
                        current.retain(|entry, _| !old.contains_key(entry));
                        if current.is_empty() {
                            latest.remove(key);
                        }
                    } else {
                        latest.remove(key);
                    }
                }
                for (key, value) in edited {
                    match baseline.get(&key) {
                        Some(old) if old == &value => {}
                        Some(old) => {
                            if let (
                                "PinOrder" | "UserPinnedApps",
                                Value::Array(base),
                                Value::Array(edit),
                                Value::Array(current),
                            ) = (
                                key.as_str(),
                                old,
                                &value,
                                latest.entry(key.clone()).or_insert(Value::Null),
                            ) && base.iter().all(Value::is_string)
                                && edit.iter().all(Value::is_string)
                                && current.iter().all(Value::is_string)
                            {
                                *current = merge_string_array(base, edit.clone(), current, true);
                            } else {
                                apply_edits(old, value, latest.entry(key).or_insert(Value::Null));
                            }
                        }
                        None if value.is_object() => {
                            apply_edits(
                                &Value::Object(Map::new()),
                                value,
                                latest.entry(key).or_insert(Value::Null),
                            );
                        }
                        None => {
                            latest.insert(key, value);
                        }
                    }
                }
            }
            (Value::Array(baseline), Value::Array(edited), Value::Array(latest))
                if baseline.iter().all(Value::is_string)
                    && edited.iter().all(Value::is_string)
                    && latest.iter().all(Value::is_string) =>
            {
                *latest = merge_string_array(baseline, edited, latest, false);
            }
            (Value::Array(baseline), Value::Array(edited), Value::Array(latest)) => {
                match merge_object_array(baseline, &edited, latest) {
                    Some(merged) => *latest = merged,
                    None => *latest = edited,
                }
            }
            (_, edited, latest) => *latest = edited,
        }
    }

    /// Stable per-element identity for object arrays: non-empty `Id` when
    /// present (`AppGroups`), otherwise non-empty `Name` (`Profiles`),
    /// otherwise non-empty `App` (`AppIconStyles`), normalized to match each
    /// field's case-insensitive uniqueness policy.
    fn object_identity(value: &Value) -> Option<String> {
        let object = value.as_object()?;
        for key in ["Id", "Name", "App"] {
            if let Some(text) = object.get(key).and_then(Value::as_str)
                && !text.is_empty()
            {
                return Some(format!("{key}:{}", ordinal_ignore_case_key(text)));
            }
        }
        None
    }

    /// Three-way merge of an object array keyed by `object_identity`, mirroring
    /// `merge_string_array`: edited order and field edits win per element,
    /// elements deleted by either side stay deleted, and elements only the
    /// latest writer added are appended. Returns `None` (caller takes the
    /// edited array wholesale) when any element lacks an identity or an
    /// identity repeats within one side, so ambiguous arrays never merge
    /// structurally.
    fn merge_object_array(
        baseline: &[Value],
        edited: &[Value],
        latest: &[Value],
    ) -> Option<Vec<Value>> {
        fn identities(values: &[Value]) -> Option<Vec<String>> {
            let mut seen: Vec<String> = Vec::with_capacity(values.len());
            for value in values {
                let id = object_identity(value)?;
                if seen.contains(&id) {
                    return None;
                }
                seen.push(id);
            }
            Some(seen)
        }
        let baseline_ids = identities(baseline)?;
        let edited_ids = identities(edited)?;
        let latest_ids = identities(latest)?;
        let by_id = |values: &[Value], ids: &[String], id: &str| {
            ids.iter()
                .position(|known| known == id)
                .map(|index| values[index].clone())
        };

        let mut merged: Vec<Value> = Vec::with_capacity(edited.len());
        for (item, id) in edited.iter().zip(&edited_ids) {
            match by_id(baseline, &baseline_ids, id) {
                Some(base) => {
                    // Deleted by the latest writer: honoured, not resurrected.
                    if let Some(current) = by_id(latest, &latest_ids, id) {
                        let mut merged_item = current;
                        apply_edits(&base, item.clone(), &mut merged_item);
                        merged.push(merged_item);
                    }
                }
                None => match by_id(latest, &latest_ids, id) {
                    // Both sides added this identity independently: merge the
                    // edited fields onto the latest copy.
                    Some(current) => {
                        let mut merged_item = current;
                        apply_edits(&Value::Object(Map::new()), item.clone(), &mut merged_item);
                        merged.push(merged_item);
                    }
                    None => merged.push(item.clone()),
                },
            }
        }
        for (item, id) in latest.iter().zip(&latest_ids) {
            if baseline_ids.contains(id) {
                continue;
            }
            if edited_ids.contains(id) {
                continue;
            }
            merged.push(item.clone());
        }
        Some(merged)
    }

    let enabled_widgets = merge_widget_membership(
        &baseline.enabled_widgets,
        &edited.enabled_widgets,
        &latest.enabled_widgets,
    );
    let installed_widgets = merge_widget_membership(
        &baseline.installed_widgets,
        &edited.installed_widgets,
        &latest.installed_widgets,
    );
    let mut merged = serde_json::to_value(latest)?;
    apply_edits(
        &serde_json::to_value(baseline)?,
        serde_json::to_value(edited)?,
        &mut merged,
    );
    let mut merged: DockSettings = serde_json::from_value(merged)?;
    merged.enabled_widgets = enabled_widgets;
    merged.installed_widgets = installed_widgets;
    Ok(merged)
}

/// Three-way merge of a string-array field (`WidgetOrder`, `PinOrder`,
/// `UserPinnedApps`, ...), where order is meaningful:
///
/// * the edited order is preserved;
/// * an element present in `baseline` but deleted by either side stays deleted
///   (an edited element the latest writer removed is dropped, and a latest element
///   the edited side removed is not resurrected);
/// * elements only the latest writer added are appended after the edited ones.
///
/// `enabled_widgets`/`installed_widgets` keep their dedicated canonical,
/// case-insensitive membership merge in `merge_widget_membership` instead.
fn merge_string_array(
    baseline: &[Value],
    edited: Vec<Value>,
    latest: &[Value],
    case_insensitive: bool,
) -> Vec<Value> {
    let contains = |list: &[Value], item: &Value| {
        if case_insensitive && let Some(needle) = item.as_str() {
            let key = ordinal_ignore_case_key(needle);
            list.iter().any(|known| {
                known
                    .as_str()
                    .is_some_and(|text| ordinal_ignore_case_key(text) == key)
            })
        } else {
            list.contains(item)
        }
    };
    let mut merged: Vec<Value> = edited
        .into_iter()
        .filter(|item| !contains(baseline, item) || contains(latest, item))
        .collect();
    for item in latest {
        if !contains(baseline, item) && !contains(&merged, item) {
            merged.push(item.clone());
        }
    }
    merged
}

fn merge_widget_membership(
    baseline: &[String],
    edited: &[String],
    latest: &[String],
) -> Vec<String> {
    let baseline = canonical_widget_list(baseline);
    let edited = canonical_widget_list(edited);
    let mut merged = canonical_widget_list(latest);
    let contains =
        |ids: &[String], id: &str| ids.iter().any(|known| known.eq_ignore_ascii_case(id));
    merged.retain(|id| !contains(&baseline, id) || contains(&edited, id));
    for id in edited {
        if !contains(&baseline, &id) && !contains(&merged, &id) {
            merged.push(id);
        }
    }
    merged
}
