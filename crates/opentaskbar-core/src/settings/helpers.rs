use crate::settings::*;

/// `extra` key of the per-display dock size map (display key -> multiplier).
pub const DISPLAY_DOCK_SCALE_KEY: &str = "DisplayDockScale";
/// Smallest and largest per-display dock size multiplier.
pub const DISPLAY_DOCK_SCALE_RANGE: (f64, f64) = (0.5, 1.5);
/// `extra` key of the per-display dock horizontal position map (display key -> `0.0..=1.0`).
pub const DISPLAY_DOCK_HORIZONTAL_POSITION_KEY: &str = "DisplayDockHorizontalPosition";

pub(crate) fn valid_monitor_reference(reference: &str, legacy_max: usize) -> bool {
    if reference.trim().is_empty() {
        return false;
    }
    let id = match reference.split_once(':') {
        Some((prefix, id))
            if prefix.eq_ignore_ascii_case("dock") || prefix.eq_ignore_ascii_case("both") =>
        {
            if id.trim().is_empty() {
                return false;
            }
            id
        }
        _ => reference,
    };
    if let Some(encoded) = id.strip_prefix("monitor-") {
        return id.len() <= 512
            && !encoded.is_empty()
            && encoded.len().is_multiple_of(2)
            && encoded.bytes().all(|byte| byte.is_ascii_hexdigit());
    }
    reference.len() <= legacy_max
}

fn valid_widget_placement_target(target: &str, legacy_max: usize) -> bool {
    if target.eq_ignore_ascii_case("none") || target.eq_ignore_ascii_case("all") {
        return true;
    }
    let (scope, payload) = target
        .split_once(':')
        .map_or((None, target), |(scope, payload)| {
            (Some(scope.trim()), payload)
        });
    let is_set = scope.is_some_and(|scope| {
        scope.eq_ignore_ascii_case("any") || scope.eq_ignore_ascii_case("except")
    });
    if scope.is_some() && !is_set {
        return valid_monitor_reference(target, legacy_max);
    }
    let displays = if is_set {
        payload.split(',').map(str::trim).collect::<Vec<_>>()
    } else {
        vec![target.trim()]
    };
    !displays.is_empty()
        && displays.iter().all(|display| {
            if display.is_empty() || display.contains(['|', '=', ':']) {
                return false;
            }
            if let Some(encoded) = display.strip_prefix("monitor-") {
                display.len() <= 512
                    && !encoded.is_empty()
                    && encoded.len().is_multiple_of(2)
                    && encoded.bytes().all(|byte| byte.is_ascii_hexdigit())
            } else {
                display.len() <= legacy_max
            }
        })
}

/// Validates the independent Dock/Island placement representation without
/// changing the validation rules for ordinary monitor references.
pub(crate) fn valid_widget_placement_reference(reference: &str, legacy_max: usize) -> bool {
    let Some((prefix, payload)) = reference.split_once(':') else {
        return valid_monitor_reference(reference, legacy_max);
    };
    if !prefix.eq_ignore_ascii_case("surfaces") {
        return valid_monitor_reference(reference, legacy_max);
    }
    // Each stable monitor ID may be up to 512 bytes, as in
    // `valid_monitor_reference`; a bounded list can be carried by either
    // surface without changing the legacy single-target forms.
    if reference.len() > legacy_max.max(512).saturating_mul(8).saturating_add(64) {
        return false;
    }
    let mut dock_seen = false;
    let mut island_seen = false;
    let mut dock_disabled = false;
    let mut island_disabled = false;
    for part in payload.split('|') {
        let Some((surface, target)) = part.split_once('=') else {
            return false;
        };
        let surface = surface.trim();
        let target = target.trim();
        let seen = if surface.eq_ignore_ascii_case("dock") {
            &mut dock_seen
        } else if surface.eq_ignore_ascii_case("island") {
            &mut island_seen
        } else {
            return false;
        };
        if *seen || target.is_empty() || target.contains(['|', '=']) {
            return false;
        }
        *seen = true;
        if target.eq_ignore_ascii_case("none") {
            if surface.eq_ignore_ascii_case("dock") {
                dock_disabled = true;
            } else {
                island_disabled = true;
            }
            continue;
        }
        if !valid_widget_placement_target(target, legacy_max) {
            return false;
        }
    }
    dock_seen && island_seen && !(dock_disabled && island_disabled)
}

/// Upper bound of Markets tickers (primary included), and so of Markets dock chips.
pub const MAX_MARKETS_SYMBOLS: usize = 8;
/// Upper bound of Kraken Spot crypto tickers, and so of Crypto dock chips.
pub const MAX_CRYPTO_WATCHLIST: usize = 8;
/// Upper bound of Stock Market tickers (primary included), and so of Stock Market dock chips.
pub const MAX_STOCK_MARKET_SYMBOLS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StockMarketPeriod {
    #[default]
    Day,
    Week,
    Month,
    Year,
}

impl StockMarketPeriod {
    fn setting_value(self) -> &'static str {
        match self {
            Self::Day => "1D",
            Self::Week => "7D",
            Self::Month => "1M",
            Self::Year => "1Y",
        }
    }

    fn from_setting(value: &str) -> Self {
        match value {
            "7D" => Self::Week,
            "1M" => Self::Month,
            "1Y" => Self::Year,
            _ => Self::Day,
        }
    }
}

pub fn null_as_i32<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<i32>::deserialize(deserializer)?.unwrap_or(6))
}

// `JsonStringEnumConverter` writes `[Flags]` enums as "None", "All" or "A, B"; older files
// sometimes carry raw integers. Both representations must round-trip.

macro_rules! bool_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal, $default:expr );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> bool {
                self.extra_bool($key, $default)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: bool) {
                self.set_extra_bool($key, $param);
            }
        )+
    };
}

macro_rules! u32_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal, $default:expr, $min:expr, $max:expr );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> u32 {
                self.extra_u32_clamped($key, $default, $min, $max)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: u32) {
                self.set_extra_u32_clamped($key, $param, $min, $max);
            }
        )+
    };
}

macro_rules! usize_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal, $default:expr, $min:expr, $max:expr );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> usize {
                self.extra_usize_clamped($key, $default, $min, $max)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: usize) {
                self.set_extra_usize_clamped($key, $param, $min, $max);
            }
        )+
    };
}

macro_rules! string_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> String {
                self.extra_string($key)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: String) {
                self.set_extra_string($key, $param);
            }
        )+
    };
}

macro_rules! string_list_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> Vec<String> {
                self.extra_string_list($key)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: Vec<String>) {
                self.set_extra_string_list($key, $param);
            }
        )+
    };
}

macro_rules! currency_settings {
    ($( $(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $key:literal, $default:expr );+ $(;)?) => {
        $(
            $(#[doc = $gdoc])*
            pub fn $get(&self) -> String {
                self.currency_code($key, $default)
            }
            $(#[doc = $sdoc])*
            pub fn $set(&mut self, $param: String) {
                self.set_currency_code($key, &$param);
            }
        )+
    };
}

macro_rules! enum_setting {
    ($(#[doc = $gdoc:expr])* $get:ident, $(#[doc = $sdoc:expr])* $set:ident, $param:ident, $ty:path, $key:literal, $default:expr, [$(($variant:expr, $name:literal)),+ $(,)?]) => {
        $(#[doc = $gdoc])*
        pub fn $get(&self) -> $ty {
            self.extra_enum($key, $default, &[$(( $variant, $name )),+])
        }
        $(#[doc = $sdoc])*
        pub fn $set(&mut self, $param: $ty) {
            self.set_extra_enum($key, $param, &[$(( $variant, $name )),+])
        }
    };
}

impl DockSettings {
    /// Resolve a display profile by its persistent identity, ignoring case.
    pub fn monitor_dock_profile(&self, id: &str) -> Option<&MonitorDockProfile> {
        self.monitor_dock_profiles
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(id))
            .map(|(_, profile)| profile)
    }

    /// Whether a connected secondary display can host routed dock widgets.
    pub fn monitor_accepts_widget_overflow(&self, id: &str) -> bool {
        match self.monitor_dock_profile(id).map(|profile| profile.mode) {
            Some(MonitorDockMode::Disabled | MonitorDockMode::LightStrip) => false,
            Some(
                MonitorDockMode::FullDock
                | MonitorDockMode::WidgetsOnly
                | MonitorDockMode::MirrorMain,
            ) => true,
            None | Some(MonitorDockMode::Inherit) => {
                let light_strip = match self.extra.get("secondary_light_strip") {
                    Some(serde_json::Value::Bool(value)) => *value,
                    None => self.show_on_all_monitors,
                    _ => false,
                };
                self.show_on_all_monitors && (self.mirror_main_dock || !light_strip)
            }
        }
    }

    pub fn monitor_dock_profile_mut(&mut self, id: &str) -> &mut MonitorDockProfile {
        let key = self
            .monitor_dock_profiles
            .keys()
            .find(|key| key.eq_ignore_ascii_case(id))
            .cloned()
            .unwrap_or_else(|| id.to_owned());
        self.monitor_dock_profiles.entry(key).or_default()
    }

    pub fn remove_monitor_dock_profile(&mut self, id: &str) {
        self.monitor_dock_profiles
            .retain(|key, _| !key.eq_ignore_ascii_case(id));
    }

    /// Apply overrides to a dock-local snapshot. The persisted global settings
    /// remain the source for fields without an override.
    pub fn apply_monitor_dock_profile(&mut self, id: &str) {
        let Some(profile) = self.monitor_dock_profile(id).cloned() else {
            return;
        };
        match profile.mode {
            MonitorDockMode::Inherit | MonitorDockMode::Disabled => {}
            MonitorDockMode::LightStrip
            | MonitorDockMode::FullDock
            | MonitorDockMode::WidgetsOnly
            | MonitorDockMode::MirrorMain => {
                self.show_on_all_monitors = true;
                self.mirror_main_dock = profile.mode == MonitorDockMode::MirrorMain;
                self.secondary_widgets = profile.mode != MonitorDockMode::LightStrip;
                self.extra.insert(
                    "secondary_light_strip".into(),
                    serde_json::Value::Bool(profile.mode == MonitorDockMode::LightStrip),
                );
                if profile.mode == MonitorDockMode::WidgetsOnly {
                    self.show_start_button = false;
                    self.show_search_button = false;
                    self.show_task_view_button = false;
                    self.show_notification_center_button = false;
                    self.show_desktop_button = false;
                    self.show_tray_button = false;
                    self.show_recycle_bin = false;
                    self.secondary_widgets = true;
                    self.stack_folders.clear();
                }
            }
        }
        if let Some(value) = profile.background {
            self.dock_background = value;
        }
        if let Some(value) = profile.opacity.filter(|value| value.is_finite()) {
            self.dock_opacity = value.clamp(0.0, 1.0);
        }
        if let Some(value) = profile.size {
            self.size = value;
        }
        if let Some(value) = profile.edge {
            self.edge = value;
        }
        if let Some(value) = profile.shell_style {
            self.dock_shell_style = value;
        }
        if let Some(value) = profile.auto_hide {
            self.auto_hide = value;
        }
        if let Some(value) = profile.width_mode {
            self.dock_width_mode = value;
        }
        if let Some(value) = profile
            .width_pixels
            .filter(|value| (72..=5000).contains(value))
        {
            self.dock_width_pixels = value;
        }
        if let Some(value) = profile
            .width_percent
            .filter(|value| (10..=100).contains(value))
        {
            self.dock_width_percent = value;
        }
        if let Some(value) = profile.height_mode {
            self.dock_height_mode = value;
        }
        if let Some(value) = profile
            .height_pixels
            .filter(|value| (20..=400).contains(value))
        {
            self.dock_height_pixels = value;
        }
        if let Some(value) = profile
            .height_percent
            .filter(|value| (2..=25).contains(value))
        {
            self.dock_height_percent = value;
        }
        if let Some(value) = profile.apps {
            self.secondary_apps = value;
        }
        if let Some(value) = profile.widgets {
            self.show_clock_widget = false;
            self.show_system_stats_widget = false;
            self.enabled_widgets = canonical_widget_list(&value);
        }
        if let Some(value) = profile.widget_order {
            self.widget_order = canonical_widget_list(&value);
        }
    }
    /// Effective launcher hotkey: custom text wins over the persisted enum choice.
    /// `"Disabled"`, `"Backspace"`, `"Esc"` and `"Escape"` are explicit opt-outs and never
    /// fall back to the legacy binding (WIP behavior).
    pub fn launcher_binding(&self) -> Option<crate::hotkey::HotkeyBinding> {
        resolve_hotkey_binding(self.custom_launcher_hotkey.as_deref(), self.launcher_hotkey)
    }

    /// Effective dock hotkey: custom text wins over the persisted enum choice.
    pub fn dock_binding(&self) -> Option<crate::hotkey::HotkeyBinding> {
        resolve_hotkey_binding(self.custom_dock_hotkey.as_deref(), self.dock_hotkey)
    }

    /// Effective island background colour (`DynamicIslandBackgroundColor`). The typed field
    /// wins; older builds kept the hex string in `extra`, so that key is the fallback. Invalid
    /// values are ignored rather than being handed to a renderer as a colour.
    pub fn dynamic_island_background_hex(&self) -> Option<&str> {
        let raw = self
            .dynamic_island_background_color
            .as_deref()
            .or_else(|| {
                self.extra
                    .get("DynamicIslandBackgroundColor")
                    .and_then(Value::as_str)
            })?
            .trim();
        let digits = raw.strip_prefix('#').unwrap_or(raw);
        (digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(raw)
    }

    #[must_use]
    pub const fn dynamic_island_style(&self) -> DynamicIslandStyle {
        self.dynamic_island_style
    }

    pub const fn set_dynamic_island_style(&mut self, style: DynamicIslandStyle) {
        self.dynamic_island_style = style;
    }

    enum_setting!(
        dynamic_island_layout,
        set_dynamic_island_layout,
        layout,
        DynamicIslandLayout,
        "DynamicIslandLayout",
        DynamicIslandLayout::Paged,
        [
            (DynamicIslandLayout::Paged, "Paged"),
            (DynamicIslandLayout::Strip, "Strip")
        ]
    );

    bool_settings! {
        dynamic_island_show_focus_widgets, set_dynamic_island_show_focus_widgets, enabled, "DynamicIslandShowFocusWidgets", true;
    }

    pub fn shrink_priority_bias(&self) -> i32 {
        self.extra_i32_clamped("ShrinkPriority", 0, -10, 10)
    }

    pub fn set_shrink_priority_bias(&mut self, value: i32) {
        self.set_extra_i32_clamped("ShrinkPriority", value, -10, 10);
    }

    u32_settings! {
        countdown_default_minutes, set_countdown_default_minutes, minutes, "CountdownDefaultMinutes", 15, 1, 180;
    }

    pub(crate) fn extra_bool(&self, key: &str, default: bool) -> bool {
        self.extra
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }

    pub(crate) fn set_extra_bool(&mut self, key: &str, value: bool) {
        self.extra.insert(key.to_owned(), Value::Bool(value));
    }

    pub(crate) fn extra_u32_clamped(&self, key: &str, default: u32, min: u32, max: u32) -> u32 {
        self.extra
            .get(key)
            .and_then(|value| {
                value
                    .as_u64()
                    .map(|v| v.clamp(u64::from(min), u64::from(max)) as u32)
                    .or_else(|| {
                        value
                            .as_i64()
                            .map(|v| v.clamp(i64::from(min), i64::from(max)) as u32)
                    })
            })
            .unwrap_or(default)
    }

    pub(crate) fn set_extra_u32_clamped(&mut self, key: &str, value: u32, min: u32, max: u32) {
        self.extra
            .insert(key.to_owned(), Value::from(value.clamp(min, max)));
    }

    pub(crate) fn extra_usize_clamped(
        &self,
        key: &str,
        default: usize,
        min: usize,
        max: usize,
    ) -> usize {
        self.extra
            .get(key)
            .and_then(|value| {
                value
                    .as_u64()
                    .map(|v| v.clamp(min as u64, max as u64) as usize)
                    .or_else(|| {
                        value
                            .as_i64()
                            .map(|v| v.clamp(min as i64, max as i64) as usize)
                    })
            })
            .unwrap_or(default)
    }

    pub(crate) fn set_extra_usize_clamped(
        &mut self,
        key: &str,
        value: usize,
        min: usize,
        max: usize,
    ) {
        self.extra
            .insert(key.to_owned(), Value::from(value.clamp(min, max) as u64));
    }

    pub(crate) fn extra_string(&self, key: &str) -> String {
        self.extra
            .get(key)
            .and_then(Value::as_str)
            .map(|value| value.trim().to_owned())
            .unwrap_or_default()
    }

    pub(crate) fn set_extra_string(&mut self, key: &str, value: String) {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            self.extra.remove(key);
        } else {
            self.extra
                .insert(key.to_owned(), Value::String(trimmed.to_owned()));
        }
    }

    pub(crate) fn extra_string_list(&self, key: &str) -> Vec<String> {
        let Some(items) = self.extra.get(key).and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(text) = item.as_str() else {
                continue;
            };
            let trimmed = text.trim();
            if !trimmed.is_empty() && seen.insert(ordinal_ignore_case_key(trimmed)) {
                out.push(trimmed.to_owned());
            }
        }
        out
    }

    pub(crate) fn set_extra_string_list(&mut self, key: &str, values: Vec<String>) {
        let mut seen = BTreeSet::new();
        let mut cleaned = Vec::with_capacity(values.len());
        for item in values {
            let trimmed = item.trim();
            if !trimmed.is_empty() && seen.insert(ordinal_ignore_case_key(trimmed)) {
                cleaned.push(Value::String(trimmed.to_owned()));
            }
        }
        if cleaned.is_empty() {
            self.extra.remove(key);
        } else {
            self.extra.insert(key.to_owned(), Value::Array(cleaned));
        }
    }

    pub(crate) fn extra_i32_clamped(&self, key: &str, default: i32, min: i32, max: i32) -> i32 {
        self.extra
            .get(key)
            .and_then(Value::as_i64)
            .map_or(default, |value| {
                value.clamp(i64::from(min), i64::from(max)) as i32
            })
    }

    pub(crate) fn set_extra_i32_clamped(&mut self, key: &str, value: i32, min: i32, max: i32) {
        self.extra
            .insert(key.to_owned(), Value::from(value.clamp(min, max)));
    }

    pub(crate) fn extra_enum<E: Copy + PartialEq>(
        &self,
        key: &str,
        default: E,
        variants: &[(E, &str)],
    ) -> E {
        let raw = self.extra.get(key).and_then(Value::as_str).map(str::trim);
        variants
            .iter()
            .find(|(_, name)| raw.is_some_and(|value| value.eq_ignore_ascii_case(name)))
            .map_or(default, |(variant, _)| *variant)
    }

    pub(crate) fn set_extra_enum<E: Copy + PartialEq>(
        &mut self,
        key: &str,
        value: E,
        variants: &[(E, &str)],
    ) {
        // Variant tables cover every variant of their enum; an unknown value
        // removes the key, which reads back as the default.
        match variants.iter().find(|(variant, _)| *variant == value) {
            Some((_, name)) => {
                self.extra
                    .insert(key.to_owned(), Value::String((*name).to_owned()));
            }
            None => {
                self.extra.remove(key);
            }
        }
    }

    // ---- N4 Dynamic Island Smart Behavior ----

    enum_setting!(
        dynamic_island_idle_mode,
        set_dynamic_island_idle_mode,
        v,
        DynamicIslandIdleMode,
        "DynamicIslandIdleMode",
        DynamicIslandIdleMode::Full,
        [
            (DynamicIslandIdleMode::Full, "Full"),
            (DynamicIslandIdleMode::Minimal, "Minimal"),
            (DynamicIslandIdleMode::Closed, "Closed")
        ]
    );

    enum_setting!(
        dynamic_island_closed_display,
        set_dynamic_island_closed_display,
        v,
        DynamicIslandClosedDisplay,
        "DynamicIslandClosedDisplay",
        DynamicIslandClosedDisplay::MinimalLine,
        [
            (DynamicIslandClosedDisplay::MinimalLine, "MinimalLine"),
            (DynamicIslandClosedDisplay::Clock, "Clock"),
            (DynamicIslandClosedDisplay::Music, "Music"),
            (DynamicIslandClosedDisplay::AiUsage, "AiUsage"),
            (DynamicIslandClosedDisplay::Hidden, "Hidden")
        ]
    );

    bool_settings! {
        dynamic_island_hover_expand, set_dynamic_island_hover_expand, enabled, "DynamicIslandHoverExpand", false;
    }

    u32_settings! {
        dynamic_island_hover_delay_ms, set_dynamic_island_hover_delay_ms, ms, "DynamicIslandHoverDelayMs", 220, 80, 1000;
        dynamic_island_auto_close_secs, set_dynamic_island_auto_close_secs, secs, "DynamicIslandAutoCloseSecs", 12, 0, 120;
    }

    bool_settings! {
        dynamic_island_follow_mouse, set_dynamic_island_follow_mouse, enabled, "DynamicIslandFollowMouse", false;
        #[doc = " Persisted Dynamic Island pin toggle so pinned state survives app restarts."] dynamic_island_pinned, set_dynamic_island_pinned, pinned, "DynamicIslandPinned", false;
    }

    /// Per-display Dynamic Island enable/disable override (`Some(true)` = explicitly
    /// enabled on this display, `Some(false)` = explicitly disabled, `None` = automatic).
    /// Stored in `extra` so existing settings contracts stay backward compatible.
    pub fn dynamic_island_display_override(&self, device: &str) -> Option<bool> {
        let key = Self::island_position_key(device);
        if key.is_empty() {
            return None;
        }
        self.extra
            .get("DynamicIslandDisplayEnabled")?
            .as_object()?
            .get(&key)?
            .as_bool()
    }

    pub fn set_dynamic_island_display_enabled(&mut self, device: &str, enabled: bool) {
        let key = Self::island_position_key(device);
        if !valid_monitor_reference(&key, 64) {
            return;
        }
        let mut map = self
            .extra
            .get("DynamicIslandDisplayEnabled")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if map.len() >= 16 && !map.contains_key(&key) {
            return;
        }
        map.insert(key, Value::Bool(enabled));
        self.extra
            .insert("DynamicIslandDisplayEnabled".to_owned(), Value::Object(map));
    }

    pub fn clear_dynamic_island_display_override(&mut self, device: &str) {
        let key = Self::island_position_key(device);
        let Some(map) = self
            .extra
            .get_mut("DynamicIslandDisplayEnabled")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        map.remove(&key);
        if map.is_empty() {
            self.extra.remove("DynamicIslandDisplayEnabled");
        }
    }

    /// Size multiplier for the dock on one display, on top of that display's own DPI
    /// (`1.0` = native). Stored in `extra` under [`DISPLAY_DOCK_SCALE_KEY`]; missing,
    /// non-finite and out-of-range values normalize here.
    pub fn display_dock_scale(&self, device: &str) -> f64 {
        let key = Self::island_position_key(device);
        self.extra
            .get(DISPLAY_DOCK_SCALE_KEY)
            .and_then(Value::as_object)
            .and_then(|map| map.get(&key))
            .and_then(Value::as_f64)
            .filter(|scale| scale.is_finite())
            .map_or(1.0, |scale| {
                scale.clamp(DISPLAY_DOCK_SCALE_RANGE.0, DISPLAY_DOCK_SCALE_RANGE.1)
            })
    }

    /// Stores a display's dock size; the native size removes the entry.
    pub fn set_display_dock_scale(&mut self, device: &str, scale: f64) {
        let key = Self::island_position_key(device);
        if !valid_monitor_reference(&key, 64) {
            return;
        }
        let mut map = self
            .extra
            .get(DISPLAY_DOCK_SCALE_KEY)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let scale = if scale.is_finite() {
            (scale.clamp(DISPLAY_DOCK_SCALE_RANGE.0, DISPLAY_DOCK_SCALE_RANGE.1) * 100.0).round()
                / 100.0
        } else {
            1.0
        };
        if (scale - 1.0).abs() < f64::EPSILON {
            map.remove(&key);
        } else if map.len() < 16 || map.contains_key(&key) {
            map.insert(key, Value::from(scale));
        }
        if map.is_empty() {
            self.extra.remove(DISPLAY_DOCK_SCALE_KEY);
        } else {
            self.extra
                .insert(DISPLAY_DOCK_SCALE_KEY.to_owned(), Value::Object(map));
        }
    }

    /// Optional per-display normalized horizontal dock position (`0.0` = left,
    /// `0.5` = center, `1.0` = right). Stored under `extra` so existing configs
    /// default safely to `None` and fall back to [`Self::position`].
    #[must_use]
    pub fn display_dock_horizontal_ratio(&self, device: &str) -> Option<f32> {
        let key = Self::island_position_key(device);
        self.extra
            .get(DISPLAY_DOCK_HORIZONTAL_POSITION_KEY)
            .and_then(Value::as_object)
            .and_then(|map| map.get(&key))
            .and_then(Value::as_f64)
            .filter(|ratio| ratio.is_finite())
            .map(|ratio| (ratio as f32).clamp(0.0, 1.0))
    }

    /// Effective normalized horizontal dock position (`0.0..=1.0`) for `device`,
    /// falling back to the global [`Self::position`] alignment when unset.
    #[must_use]
    pub fn effective_dock_horizontal_ratio(&self, device: &str) -> f32 {
        self.display_dock_horizontal_ratio(device)
            .unwrap_or_else(|| self.position.horizontal_ratio())
    }

    /// Stores a clamped, 1%-quantized horizontal dock ratio for `device`.
    pub fn set_display_dock_horizontal_ratio(&mut self, device: &str, ratio: f32) {
        let key = Self::island_position_key(device);
        if !valid_monitor_reference(&key, 64) || !ratio.is_finite() {
            return;
        }
        let mut map = self
            .extra
            .get(DISPLAY_DOCK_HORIZONTAL_POSITION_KEY)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if map.len() >= 16 && !map.contains_key(&key) {
            return;
        }
        let quantized = (f64::from(ratio.clamp(0.0, 1.0)) * 100.0).round() / 100.0;
        map.insert(key, Value::from(quantized));
        self.extra.insert(
            DISPLAY_DOCK_HORIZONTAL_POSITION_KEY.to_owned(),
            Value::Object(map),
        );
    }

    /// Removes any saved per-display horizontal dock ratio for `device`.
    pub fn clear_display_dock_horizontal_ratio(&mut self, device: &str) {
        let key = Self::island_position_key(device);
        let Some(map) = self
            .extra
            .get_mut(DISPLAY_DOCK_HORIZONTAL_POSITION_KEY)
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        map.remove(&key);
        if map.is_empty() {
            self.extra.remove(DISPLAY_DOCK_HORIZONTAL_POSITION_KEY);
        }
    }

    /// Removes all saved per-display horizontal dock ratios so the global
    /// [`Self::position`] alignment takes effect everywhere.
    pub fn clear_all_display_dock_horizontal_ratios(&mut self) {
        self.extra.remove(DISPLAY_DOCK_HORIZONTAL_POSITION_KEY);
    }

    /// A dragged island's saved landing spot: `(device, dx_dips, dy_dips)`.
    /// Keyed by the manager key (device name or `FOLLOW_MOUSE_KEY`) so several
    /// islands keep independent spots. Stored under `extra` so no typed field /
    /// contract snapshot changes.
    fn island_position_key(key: &str) -> String {
        key.trim()
            .trim_start_matches(r"\\.\")
            .trim_start_matches('*')
            .to_ascii_lowercase()
    }

    pub fn dynamic_island_custom_position(&self, key: &str) -> Option<(String, f32, f32)> {
        let positions = self.extra.get("DynamicIslandCustomPositions")?;
        let key = Self::island_position_key(key);
        let item = positions.get(key)?;
        if !item.is_object() {
            return None;
        }
        let device = item.get("device")?.as_str()?.trim().to_owned();
        if !valid_monitor_reference(&device, 64) {
            return None;
        }
        let as_f32 = |field: &str| -> Option<f32> {
            let value = item.get(field)?.as_f64()?;
            value.is_finite().then_some(value as f32)
        };
        let dx_dips = as_f32("dx")?;
        let dy_dips = as_f32("dy")?;
        Some((device, dx_dips, dy_dips))
    }

    pub fn set_dynamic_island_custom_position(
        &mut self,
        key: &str,
        device: &str,
        dx: f32,
        dy: f32,
    ) {
        let key = Self::island_position_key(key);
        if !valid_monitor_reference(&key, 64)
            || !valid_monitor_reference(device, 64)
            || !dx.is_finite()
            || !dy.is_finite()
        {
            return;
        }
        let mut positions = self
            .extra
            .get("DynamicIslandCustomPositions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if positions.len() >= 16 && !positions.contains_key(&key) {
            return;
        }
        let mut item = Map::new();
        item.insert("device".to_owned(), Value::String(device.trim().to_owned()));
        item.insert("dx".to_owned(), Value::from(f64::from(dx)));
        item.insert("dy".to_owned(), Value::from(f64::from(dy)));
        positions.insert(key, Value::Object(item));
        self.extra.insert(
            "DynamicIslandCustomPositions".to_owned(),
            Value::Object(positions),
        );
    }

    /// Optional normalized horizontal position over the available monitor width.
    pub fn dynamic_island_horizontal_ratio(&self, key: &str) -> Option<f32> {
        self.dynamic_island_custom_position(key)?;
        let ratio = self
            .extra
            .get("DynamicIslandCustomPositions")?
            .get(Self::island_position_key(key))?
            .get("horizontalRatio")?
            .as_f64()?;
        (ratio.is_finite() && (0.0..=1.0).contains(&ratio)).then_some(ratio as f32)
    }

    pub fn set_dynamic_island_horizontal_ratio(&mut self, key: &str, device: &str, ratio: f32) {
        if !ratio.is_finite() {
            return;
        }
        self.set_dynamic_island_custom_position(key, device, 0.0, 0.0);
        if let Some(item) = self
            .extra
            .get_mut("DynamicIslandCustomPositions")
            .and_then(|positions| positions.get_mut(Self::island_position_key(key)))
            .and_then(Value::as_object_mut)
        {
            item.insert(
                "horizontalRatio".to_owned(),
                Value::from(f64::from(ratio.clamp(0.0, 1.0))),
            );
        }
    }

    pub fn clear_dynamic_island_custom_position(&mut self, key: &str) {
        let key = Self::island_position_key(key);
        let Some(positions) = self
            .extra
            .get_mut("DynamicIslandCustomPositions")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        positions.remove(&key);
        if positions.is_empty() {
            self.extra.remove("DynamicIslandCustomPositions");
        }
    }

    pub fn dynamic_island_scale(&self) -> f32 {
        self.extra
            .get("DynamicIslandScale")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .map_or(1.0, |value| (value as f32).clamp(0.8, 1.35))
    }

    pub fn set_dynamic_island_scale(&mut self, scale: f32) {
        let clamped = if scale.is_finite() {
            scale.clamp(0.8, 1.35)
        } else {
            1.0
        };
        self.extra.insert(
            "DynamicIslandScale".to_owned(),
            Value::from(f64::from(clamped)),
        );
    }

    // ---- N1 System HUDs ----

    bool_settings! {
        hud_volume_enabled, set_hud_volume_enabled, enabled, "HudVolumeEnabled", true;
        hud_brightness_enabled, set_hud_brightness_enabled, enabled, "HudBrightnessEnabled", true;
        hud_capslock_enabled, set_hud_capslock_enabled, enabled, "HudCapsLockEnabled", true;
        hud_keyboard_lang_enabled, set_hud_keyboard_lang_enabled, enabled, "HudKeyboardLangEnabled", true;
        hud_power_enabled, set_hud_power_enabled, enabled, "HudPowerEnabled", true;
        hud_network_enabled, set_hud_network_enabled, enabled, "HudNetworkEnabled", true;
        hud_bluetooth_enabled, set_hud_bluetooth_enabled, enabled, "HudBluetoothEnabled", true;
    }

    u32_settings! {
        hud_duration_ms, set_hud_duration_ms, ms, "HudDurationMs", 1600, 600, 6000;
    }

    // ---- O5 Windows Notification Mirroring ----

    bool_settings! {
        island_notifications_enabled, set_island_notifications_enabled, enabled, "IslandNotificationsEnabled", true;
    }

    u32_settings! {
        island_notifications_duration_ms, set_island_notifications_duration_ms, ms, "IslandNotificationsDurationMs", 4500, 1500, 12000;
    }

    bool_settings! {
        island_notifications_respect_focus, set_island_notifications_respect_focus, enabled, "IslandNotificationsRespectFocus", true;
    }

    string_list_settings! {
        island_notifications_muted_apps, set_island_notifications_muted_apps, apps, "IslandNotificationsMutedApps";
    }

    // ---- N2 File Shelf ----

    usize_settings! {
        shelf_max_items, set_shelf_max_items, max_items, "ShelfMaxItems", 16, 4, 32;
    }

    bool_settings! {
        shelf_confirm_clear, set_shelf_confirm_clear, enabled, "ShelfConfirmClear", true;
    }

    // ---- Currency reference widget ----

    currency_settings! {
        currency_base, set_currency_base, code, "CurrencyBase", "USD";
        currency_quote, set_currency_quote, code, "CurrencyQuote", "TRY";
    }

    u32_settings! {
        currency_refresh_minutes, set_currency_refresh_minutes, minutes, "CurrencyRefreshMinutes", 30, 15, 120;
    }

    bool_settings! {
        currency_show_change, set_currency_show_change, enabled, "CurrencyShowChange", true;
    }

    /// Additional currency pairs, each shown as its own dock chip next to the primary one.
    ///
    /// The primary pair stays in `CurrencyBase`/`CurrencyQuote`, so a settings file from
    /// before multi-pair support opens as exactly one currency widget, and older builds keep
    /// reading the same primary pair. Entries equal to the primary pair, self-pairs and
    /// duplicates are dropped; at most [`MAX_CURRENCY_PAIRS`] pairs exist in total.
    pub fn currency_extra_pairs(&self) -> Vec<(String, String)> {
        let primary = (self.currency_base(), self.currency_quote());
        let mut out: Vec<(String, String)> = Vec::new();
        for entry in self.extra_string_list("CurrencyExtraPairs") {
            let Some(pair) = parse_currency_pair_token(&entry) else {
                continue;
            };
            if pair != primary && !out.contains(&pair) {
                out.push(pair);
            }
            if out.len() + 1 >= MAX_CURRENCY_PAIRS {
                break;
            }
        }
        out
    }

    /// Stores the additional pairs exactly as [`Self::currency_extra_pairs`] reads them, so a
    /// dropped entry (primary pair, self-pair, duplicate) cannot reappear later, e.g. after
    /// the primary pair changes.
    pub fn set_currency_extra_pairs(&mut self, pairs: &[(String, String)]) {
        let primary = (self.currency_base(), self.currency_quote());
        let mut kept: Vec<(String, String)> = Vec::new();
        for (base, quote) in pairs {
            let (Some(base), Some(quote)) = (
                normalized_currency_code(base),
                normalized_currency_code(quote),
            ) else {
                continue;
            };
            let pair = (base, quote);
            if pair.0 != pair.1 && pair != primary && !kept.contains(&pair) {
                kept.push(pair);
            }
        }
        let tokens = kept
            .into_iter()
            .take(MAX_CURRENCY_PAIRS - 1)
            .map(|(base, quote)| format!("{base}-{quote}"))
            .collect();
        self.set_extra_string_list("CurrencyExtraPairs", tokens);
    }

    /// Removes the additional pair behind a `currency:<BASE>-<QUOTE>` chip. Returns `false`
    /// for any other ID (including the primary `currency` chip, which the widget toggle owns).
    pub fn remove_currency_instance(&mut self, id: &str) -> bool {
        let Some(pair) = parse_currency_instance_id(id) else {
            return false;
        };
        let mut pairs = self.currency_extra_pairs();
        let before = pairs.len();
        pairs.retain(|existing| *existing != pair);
        if pairs.len() == before {
            return false;
        }
        self.set_currency_extra_pairs(&pairs);
        true
    }

    /// Every configured pair, primary first.
    pub fn currency_pairs(&self) -> Vec<(String, String)> {
        let mut pairs = vec![(self.currency_base(), self.currency_quote())];
        pairs.extend(self.currency_extra_pairs());
        pairs
    }

    /// Dock widget IDs of the configured currency instances: the primary pair keeps the
    /// catalog ID `currency`, additional pairs use [`currency_instance_id`].
    pub fn currency_instance_ids(&self) -> Vec<String> {
        std::iter::once("currency".to_owned())
            .chain(
                self.currency_extra_pairs()
                    .iter()
                    .map(|(base, quote)| currency_instance_id(base, quote)),
            )
            .collect()
    }

    /// The pair a currency dock chip shows: the primary pair for the catalog ID, the pair
    /// encoded in an instance ID otherwise.
    pub fn currency_pair_for_widget(&self, id: &str) -> Option<(String, String)> {
        let id = id.trim();
        if id.eq_ignore_ascii_case("currency") {
            return Some((self.currency_base(), self.currency_quote()));
        }
        parse_currency_instance_id(id)
    }

    // ---- Weather extra cities ----

    /// Additional Weather cities, each shown as its own `weather@<slug>` chip.
    /// The primary city stays in `weather_city`/`weather_place`, so an older
    /// file opens as exactly one weather chip. Entries equal to the primary,
    /// duplicates and slug collisions are dropped; at most
    /// [`MAX_WEATHER_LOCATIONS`] locations exist in total.
    pub fn weather_extra_cities(&self) -> Vec<String> {
        let primary = self.weather_city.trim();
        let mut out: Vec<String> = Vec::new();
        let mut slugs: Vec<String> = Vec::new();
        for entry in self.extra_string_list("WeatherExtraCities") {
            if entry.eq_ignore_ascii_case(primary) {
                continue;
            }
            let slug = location_slug(&entry);
            if !slug.is_empty() && slugs.contains(&slug) {
                continue;
            }
            slugs.push(slug);
            out.push(entry);
            if out.len() + 1 >= MAX_WEATHER_LOCATIONS {
                break;
            }
        }
        out
    }

    pub fn set_weather_extra_cities(&mut self, cities: &[String]) {
        let primary = self.weather_city.trim().to_owned();
        let mut kept: Vec<String> = Vec::new();
        let mut slugs: Vec<String> = Vec::new();
        for city in cities {
            let city = city.trim();
            if city.is_empty() || city.eq_ignore_ascii_case(&primary) {
                continue;
            }
            if kept.iter().any(|c| c.eq_ignore_ascii_case(city)) {
                continue;
            }
            let slug = location_slug(city);
            if !slug.is_empty() && slugs.contains(&slug) {
                continue;
            }
            slugs.push(slug);
            kept.push(city.to_owned());
        }
        self.set_extra_string_list(
            "WeatherExtraCities",
            kept.into_iter().take(MAX_WEATHER_LOCATIONS - 1).collect(),
        );
    }

    /// Every configured weather city, primary first.
    pub fn weather_cities(&self) -> Vec<String> {
        let mut cities = vec![self.weather_city.trim().to_owned()];
        cities.extend(self.weather_extra_cities());
        cities
    }

    /// Dock widget IDs: primary keeps `weather`, extras use `weather@<slug>`.
    pub fn weather_instance_ids(&self) -> Vec<String> {
        std::iter::once("weather".to_owned())
            .chain(
                self.weather_extra_cities()
                    .iter()
                    .enumerate()
                    .map(|(index, city)| weather_instance_id_at(city, index)),
            )
            .collect()
    }

    /// City a weather chip shows: primary for `weather`, the extra named by a
    /// `weather@<slug>` instance ID otherwise.
    pub fn weather_city_for_widget(&self, id: &str) -> Option<String> {
        if split_location_instance(id).is_none() {
            return Some(self.weather_city.trim().to_owned());
        }
        // Unknown slug: fall back to the primary so a stale chip still renders.
        Some(
            self.weather_extra_cities()
                .iter()
                .enumerate()
                .find(|(index, city)| {
                    weather_instance_id_at(city, *index).eq_ignore_ascii_case(id.trim())
                })
                .map_or_else(
                    || self.weather_city.trim().to_owned(),
                    |(_, city)| city.clone(),
                ),
        )
    }

    /// Removes the extra city behind a `weather@<slug>` chip.
    pub fn remove_weather_instance(&mut self, id: &str) -> bool {
        if split_location_instance(id).is_none() {
            return false;
        }
        let extras = self.weather_extra_cities();
        let kept: Vec<String> = extras
            .iter()
            .enumerate()
            .filter(|(index, city)| {
                !weather_instance_id_at(city, *index).eq_ignore_ascii_case(id.trim())
            })
            .map(|(_, city)| city.clone())
            .collect();
        if kept.len() == extras.len() {
            return false;
        }
        self.set_weather_extra_cities(&kept);
        true
    }

    // ---- Prayer extra locations ----

    /// Additional prayer locations (`(country, city)`), each its own
    /// `prayer@<slug>` chip. Method stays global. At most
    /// [`MAX_PRAYER_LOCATIONS`] locations exist in total.
    pub fn prayer_extra_locations(&self) -> Vec<(String, String)> {
        let primary = self
            .prayer_location()
            .map(|(c, city)| (c.trim().to_ascii_uppercase(), city.trim().to_owned()));
        let mut out: Vec<(String, String)> = Vec::new();
        for entry in self.extra_string_list("PrayerExtraLocations") {
            let Some(location) = parse_prayer_location_token(&entry) else {
                continue;
            };
            if primary.as_ref() == Some(&location) {
                continue;
            }
            if out.iter().any(|existing| {
                existing.0 == location.0 && existing.1.eq_ignore_ascii_case(&location.1)
            }) {
                continue;
            }
            out.push(location);
            if out.len() + 1 >= MAX_PRAYER_LOCATIONS {
                break;
            }
        }
        out
    }

    pub fn set_prayer_extra_locations(&mut self, locations: &[(String, String)]) {
        let primary = self
            .prayer_location()
            .map(|(c, city)| (c.trim().to_ascii_uppercase(), city.trim().to_owned()));
        let mut kept: Vec<(String, String)> = Vec::new();
        for (country, city) in locations {
            let Some(location) = parse_prayer_location_token(&format!(
                "{}|{}",
                country.trim(),
                city.trim().replace('|', " ")
            )) else {
                continue;
            };
            if primary.as_ref() == Some(&location) {
                continue;
            }
            if kept.iter().any(|existing| {
                existing.0 == location.0 && existing.1.eq_ignore_ascii_case(&location.1)
            }) {
                continue;
            }
            kept.push(location);
        }
        self.set_extra_string_list(
            "PrayerExtraLocations",
            kept.into_iter()
                .take(MAX_PRAYER_LOCATIONS - 1)
                .map(|(c, city)| format!("{c}|{city}"))
                .collect(),
        );
    }

    /// Dock widget IDs: primary keeps `prayer`, extras use `prayer@<slug>`.
    pub fn prayer_instance_ids(&self) -> Vec<String> {
        std::iter::once("prayer".to_owned())
            .chain(
                self.prayer_extra_locations()
                    .iter()
                    .enumerate()
                    .map(|(index, (country, city))| prayer_instance_id_at(country, city, index)),
            )
            .collect()
    }

    /// Location a prayer chip shows: primary for `prayer`, the extra named by
    /// a `prayer@<slug>` instance ID otherwise.
    pub fn prayer_location_for_widget(&self, id: &str) -> Option<(String, String)> {
        if split_location_instance(id).is_none() {
            return self
                .prayer_location()
                .map(|(c, city)| (c.trim().to_ascii_uppercase(), city.trim().to_owned()));
        }
        self.prayer_extra_locations()
            .iter()
            .enumerate()
            .find(|(index, (country, city))| {
                prayer_instance_id_at(country, city, *index).eq_ignore_ascii_case(id.trim())
            })
            .map(|(_, location)| location.clone())
            .or_else(|| {
                self.prayer_location()
                    .map(|(c, city)| (c.trim().to_ascii_uppercase(), city.trim().to_owned()))
            })
    }

    /// Removes the extra location behind a `prayer@<slug>` chip.
    pub fn remove_prayer_instance(&mut self, id: &str) -> bool {
        if split_location_instance(id).is_none() {
            return false;
        }
        let extras = self.prayer_extra_locations();
        let kept: Vec<(String, String)> = extras
            .iter()
            .enumerate()
            .filter(|(index, (country, city))| {
                !prayer_instance_id_at(country, city, *index).eq_ignore_ascii_case(id.trim())
            })
            .map(|(_, location)| location.clone())
            .collect();
        if kept.len() == extras.len() {
            return false;
        }
        self.set_prayer_extra_locations(&kept);
        true
    }

    fn currency_code(&self, key: &str, default: &str) -> String {
        self.extra_str(key).map_or_else(
            || default.to_owned(),
            |value| normalized_currency_code(value).unwrap_or_default(),
        )
    }

    fn set_currency_code(&mut self, key: &str, value: &str) {
        self.set_extra_string(key, normalized_currency_code(value).unwrap_or_default());
    }

    // ---- Markets widget ----

    /// Additional Markets tickers, each shown as its own `markets:<SYMBOL>` chip on the dock.
    pub fn markets_extra_symbols(&self) -> Vec<String> {
        let primary = normalized_market_symbol(&self.markets_primary_symbol)
            .unwrap_or_else(default_markets_primary_symbol);
        let mut out = Vec::new();
        for entry in self.extra_string_list("MarketsExtraSymbols") {
            let Some(symbol) = normalized_market_symbol(&entry) else {
                continue;
            };
            if symbol != primary && !out.contains(&symbol) {
                out.push(symbol);
            }
            if out.len() + 1 >= MAX_MARKETS_SYMBOLS {
                break;
            }
        }
        out
    }

    /// Every configured Markets ticker, primary first.
    pub fn markets_symbols(&self) -> Vec<String> {
        let primary = normalized_market_symbol(&self.markets_primary_symbol)
            .unwrap_or_else(default_markets_primary_symbol);
        let mut out = vec![primary];
        out.extend(self.markets_extra_symbols());
        out
    }

    /// Replaces the full Markets ticker list, keeping the first entry as `markets_primary_symbol`.
    pub fn set_markets_symbols(&mut self, symbols: &[String]) {
        let mut unique = Vec::new();
        for entry in symbols {
            let Some(symbol) = normalized_market_symbol(entry) else {
                continue;
            };
            if !unique.contains(&symbol) {
                unique.push(symbol);
            }
            if unique.len() >= MAX_MARKETS_SYMBOLS {
                break;
            }
        }
        if let Some((first, rest)) = unique.split_first() {
            self.markets_primary_symbol.clone_from(first);
            self.set_extra_string_list("MarketsExtraSymbols", rest.to_vec());
        }
    }

    /// The Markets ticker shown by a dock chip (`markets` -> primary, `markets:<SYM>` -> `<SYM>`).
    pub fn markets_symbol_for_widget(&self, id: &str) -> Option<String> {
        let id = id.trim();
        if id.eq_ignore_ascii_case("markets") {
            return Some(
                normalized_market_symbol(&self.markets_primary_symbol)
                    .unwrap_or_else(default_markets_primary_symbol),
            );
        }
        parse_markets_instance_id(id)
    }

    // ---- Kraken Spot crypto widget ----

    pub fn crypto_watchlist(&self) -> Vec<String> {
        let symbols = self.extra_string_list("CryptoWatchlist");
        if symbols.is_empty() {
            return ["BTC", "ETH"].map(str::to_owned).to_vec();
        }
        let mut out = Vec::new();
        for symbol in symbols {
            let Some(symbol) = normalized_crypto_symbol(&symbol) else {
                continue;
            };
            if !out.contains(&symbol) {
                out.push(symbol);
            }
            if out.len() >= MAX_CRYPTO_WATCHLIST {
                break;
            }
        }
        out
    }

    pub fn set_crypto_watchlist(&mut self, symbols: Vec<String>) {
        let mut out = Vec::new();
        for symbol in symbols {
            let Some(symbol) = normalized_crypto_symbol(&symbol) else {
                continue;
            };
            if !out.contains(&symbol) {
                out.push(symbol);
            }
            if out.len() >= MAX_CRYPTO_WATCHLIST {
                break;
            }
        }
        self.set_extra_string_list("CryptoWatchlist", out);
    }

    /// Dock widget IDs of the configured Crypto instances (`crypto`, `crypto:<SYMBOL>`, ...).
    pub fn crypto_instance_ids(&self) -> Vec<String> {
        std::iter::once("crypto".to_owned())
            .chain(
                self.crypto_watchlist()
                    .into_iter()
                    .skip(1)
                    .map(|symbol| crypto_instance_id(&symbol)),
            )
            .collect()
    }

    /// Returns the normalized pinned crypto ticker, or `None` when unset or invalid.
    pub fn crypto_pinned_symbol(&self) -> Option<String> {
        normalized_crypto_symbol(&self.crypto_pinned_symbol)
    }

    /// Pins a crypto ticker to the primary `crypto` dock chip without reordering `CryptoWatchlist`.
    /// Passing an empty or invalid value clears the pin.
    pub fn set_crypto_pinned(&mut self, symbol: impl AsRef<str>) {
        self.crypto_pinned_symbol = normalized_crypto_symbol(symbol.as_ref()).unwrap_or_default();
    }

    /// The Crypto symbol shown by a dock chip (`crypto` -> pinned symbol if present in the
    /// watchlist, otherwise the first watchlist entry; `crypto:<SYM>` -> `<SYM>`).
    pub fn crypto_symbol_for_widget(&self, id: &str) -> Option<String> {
        let id = id.trim();
        if id.eq_ignore_ascii_case("crypto") {
            let watchlist = self.crypto_watchlist();
            if let Some(pinned) = self.crypto_pinned_symbol()
                && watchlist.iter().any(|item| item == &pinned)
            {
                return Some(pinned);
            }
            return watchlist.into_iter().next();
        }
        parse_crypto_instance_id(id)
    }

    /// Removes the additional ticker behind a `crypto:<SYMBOL>` chip.
    pub fn remove_crypto_instance(&mut self, id: &str) -> bool {
        let Some(symbol) = parse_crypto_instance_id(id) else {
            return false;
        };
        let mut watchlist = self.crypto_watchlist();
        let before = watchlist.len();
        watchlist.retain(|existing| *existing != symbol);
        if watchlist.len() == before || watchlist.is_empty() {
            return false;
        }
        self.set_crypto_watchlist(watchlist);
        true
    }

    pub fn crypto_quote(&self) -> String {
        let quote = self.extra_str("CryptoQuote").unwrap_or("USD");
        normalized_crypto_quote(quote).unwrap_or_else(|| "USD".to_owned())
    }

    pub fn set_crypto_quote(&mut self, quote: String) {
        self.set_extra_string(
            "CryptoQuote",
            normalized_crypto_quote(&quote).unwrap_or_else(|| "USD".to_owned()),
        );
    }

    u32_settings! {
        crypto_refresh_minutes, set_crypto_refresh_minutes, minutes, "CryptoRefreshMinutes", 5, 5, 60;
    }

    pub fn crypto_period_hours(&self) -> u32 {
        let period = self.extra_u32_clamped("CryptoPeriodHours", 24, 1, 168);
        match period {
            1 | 24 | 168 => period,
            _ => 24,
        }
    }

    pub fn set_crypto_period_hours(&mut self, hours: u32) {
        self.set_extra_u32_clamped(
            "CryptoPeriodHours",
            if matches!(hours, 1 | 24 | 168) {
                hours
            } else {
                24
            },
            1,
            168,
        );
    }

    // ---- Stock Market widget ----

    pub fn stock_market_symbol(&self) -> String {
        self.extra_str("StockMarketSymbol").map_or_else(
            || "MSFT".to_owned(),
            |value| normalized_stock_symbol(value).unwrap_or_default(),
        )
    }

    pub fn set_stock_market_symbol(&mut self, symbol: String) {
        if let Some(symbol) = normalized_stock_symbol(&symbol) {
            self.set_extra_string("StockMarketSymbol", symbol);
            let extra = self.stock_market_extra_symbols();
            self.set_stock_market_extra_symbols(&extra);
        }
    }

    /// Additional Stock Market tickers, each shown as its own `stockmarket:<SYMBOL>` chip.
    pub fn stock_market_extra_symbols(&self) -> Vec<String> {
        let primary = self.stock_market_symbol();
        let mut out = Vec::new();
        for entry in self.extra_string_list("StockMarketExtraSymbols") {
            let Some(symbol) = normalized_stock_symbol(&entry) else {
                continue;
            };
            if symbol != primary && !out.contains(&symbol) {
                out.push(symbol);
            }
            if out.len() + 1 >= MAX_STOCK_MARKET_SYMBOLS {
                break;
            }
        }
        out
    }

    pub fn set_stock_market_extra_symbols(&mut self, symbols: &[String]) {
        let primary = self.stock_market_symbol();
        let mut kept = Vec::new();
        for entry in symbols {
            let Some(symbol) = normalized_stock_symbol(entry) else {
                continue;
            };
            if symbol != primary && !kept.contains(&symbol) {
                kept.push(symbol);
            }
            if kept.len() + 1 >= MAX_STOCK_MARKET_SYMBOLS {
                break;
            }
        }
        self.set_extra_string_list("StockMarketExtraSymbols", kept);
    }

    /// Every configured Stock Market ticker, primary first.
    pub fn stock_market_symbols(&self) -> Vec<String> {
        let mut out = Vec::new();
        let primary = self.stock_market_symbol();
        if !primary.is_empty() {
            out.push(primary);
        }
        out.extend(self.stock_market_extra_symbols());
        out
    }

    /// Dock widget IDs of the configured Stock Market instances (`stockmarket`, `stockmarket:<SYMBOL>`, ...).
    pub fn stock_market_instance_ids(&self) -> Vec<String> {
        std::iter::once("stockmarket".to_owned())
            .chain(
                self.stock_market_extra_symbols()
                    .iter()
                    .map(|symbol| stock_market_instance_id(symbol)),
            )
            .collect()
    }

    /// The Stock Market ticker shown by a dock chip.
    pub fn stock_market_symbol_for_widget(&self, id: &str) -> Option<String> {
        let id = id.trim();
        if id.eq_ignore_ascii_case("stockmarket") {
            let primary = self.stock_market_symbol();
            return (!primary.is_empty()).then_some(primary);
        }
        parse_stock_market_instance_id(id)
    }

    /// Removes the additional ticker behind a `stockmarket:<SYMBOL>` chip.
    pub fn remove_stock_market_instance(&mut self, id: &str) -> bool {
        let Some(symbol) = parse_stock_market_instance_id(id) else {
            return false;
        };
        let mut extra = self.stock_market_extra_symbols();
        let before = extra.len();
        extra.retain(|existing| *existing != symbol);
        if extra.len() == before {
            return false;
        }
        self.set_stock_market_extra_symbols(&extra);
        true
    }

    pub fn stock_market_exchange(&self) -> String {
        self.extra_str("StockMarketExchange").map_or_else(
            || "NASDAQ".to_owned(),
            |value| normalized_stock_exchange(value).unwrap_or_else(|| "NASDAQ".to_owned()),
        )
    }

    pub fn set_stock_market_exchange(&mut self, exchange: String) {
        self.set_extra_string(
            "StockMarketExchange",
            normalized_stock_exchange(&exchange).unwrap_or_else(|| "NASDAQ".to_owned()),
        );
    }

    u32_settings! {
        stock_market_refresh_minutes, set_stock_market_refresh_minutes, minutes, "StockMarketRefreshMinutes", 15, 15, 60;
    }

    pub fn stock_market_period(&self) -> StockMarketPeriod {
        self.extra_str("StockMarketPeriod")
            .map(StockMarketPeriod::from_setting)
            .unwrap_or_default()
    }

    pub fn set_stock_market_period(&mut self, period: StockMarketPeriod) {
        self.set_extra_string("StockMarketPeriod", period.setting_value().to_owned());
    }

    pub fn stock_market_credential_revision(&self) -> u32 {
        self.extra_u32_clamped("StockMarketCredentialRevision", 0, 0, u32::MAX)
    }

    pub fn mark_stock_market_credentials_changed(&mut self) {
        self.set_extra_u32_clamped(
            "StockMarketCredentialRevision",
            self.stock_market_credential_revision().wrapping_add(1),
            0,
            u32::MAX,
        );
    }

    // ---- Git Status widget ----

    string_settings! {
        git_status_repo_path, set_git_status_repo_path, path, "GitStatusRepoPath";
    }

    u32_settings! {
        git_status_refresh_seconds, set_git_status_refresh_seconds, seconds, "GitStatusRefreshSeconds", 30, 15, 300;
    }

    bool_settings! {
        git_status_show_branch, set_git_status_show_branch, show, "GitStatusShowBranch", true;
        git_status_show_changes, set_git_status_show_changes, show, "GitStatusShowChanges", true;
    }

    /// Additional repositories, each shown as its own `gitstatus:<n>` chip
    /// (the primary repository keeps the plain `gitstatus` chip).
    pub fn git_status_extra_repo_paths(&self) -> Vec<String> {
        normalized_git_status_extra_repo_paths(
            &self.extra_string_list("GitStatusExtraRepoPaths"),
            &self.git_status_repo_path(),
        )
    }

    pub fn set_git_status_extra_repo_paths(&mut self, paths: Vec<String>) {
        let primary = self.git_status_repo_path();
        let cleaned = normalized_git_status_extra_repo_paths(&paths, &primary);
        self.set_extra_string_list("GitStatusExtraRepoPaths", cleaned);
    }

    /// Dock widget IDs of the configured Git Status instances (`gitstatus`, `gitstatus:1`, ...).
    pub fn git_status_instance_ids(&self) -> Vec<String> {
        std::iter::once("gitstatus".to_owned())
            .chain(
                self.git_status_extra_repo_paths()
                    .iter()
                    .enumerate()
                    .map(|(index, _)| format!("gitstatus:{}", index + 1)),
            )
            .collect()
    }

    /// Removes the additional repository behind a `gitstatus:<n>` chip.
    pub fn remove_git_status_instance(&mut self, id: &str) -> bool {
        let Some(index) = parse_git_status_instance_id(id) else {
            return false;
        };
        let mut extra = self.git_status_extra_repo_paths();
        if index == 0 || index > extra.len() {
            return false;
        }
        extra.remove(index - 1);
        self.set_git_status_extra_repo_paths(extra);
        true
    }

    // ---- GitHub Activity widget ----

    pub fn github_activity_repositories(&self) -> Vec<String> {
        let configured = self
            .extra
            .get("GitHubActivityRepositories")
            .and_then(Value::as_array);
        let values: Vec<String> = configured.map_or_else(
            || {
                self.extra_str("GitHubActivityRepository")
                    .map(String::from)
                    .into_iter()
                    .collect()
            },
            |values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(std::borrow::ToOwned::to_owned)
                    .collect()
            },
        );
        normalized_github_repositories(&values)
    }

    pub fn set_github_activity_repositories(&mut self, repositories: Vec<String>) {
        let repositories = normalized_github_repositories(&repositories);
        self.extra.insert(
            "GitHubActivityRepositories".to_owned(),
            Value::Array(repositories.into_iter().map(Value::String).collect()),
        );
        self.extra.remove("GitHubActivityRepository");
    }

    pub fn github_activity_repository(&self) -> String {
        self.github_activity_repositories()
            .into_iter()
            .next()
            .unwrap_or_default()
    }

    pub fn set_github_activity_repository(&mut self, repository: String) {
        if let Some(repository) = normalized_github_repository(&repository) {
            self.set_github_activity_repositories(vec![repository]);
        }
    }

    /// Additional GitHub usernames, each shown as its own `githubactivity:<n>`
    /// chip (the primary, token-account chip keeps the plain id).
    pub fn github_activity_extra_usernames(&self) -> Vec<String> {
        normalized_github_usernames(&self.extra_string_list("GitHubActivityExtraUsernames"))
    }

    pub fn set_github_activity_extra_usernames(&mut self, usernames: Vec<String>) {
        let cleaned = normalized_github_usernames(&usernames);
        self.set_extra_string_list("GitHubActivityExtraUsernames", cleaned);
    }

    /// Dock widget IDs of the configured GitHub Activity instances.
    pub fn github_activity_instance_ids(&self) -> Vec<String> {
        std::iter::once("githubactivity".to_owned())
            .chain(
                self.github_activity_extra_usernames()
                    .iter()
                    .enumerate()
                    .map(|(index, _)| format!("githubactivity:{}", index + 1)),
            )
            .collect()
    }

    /// Removes the additional username behind a `githubactivity:<n>` chip.
    pub fn remove_github_activity_instance(&mut self, id: &str) -> bool {
        let Some(index) = parse_github_activity_instance_id(id) else {
            return false;
        };
        let mut extra = self.github_activity_extra_usernames();
        if index == 0 || index > extra.len() {
            return false;
        }
        extra.remove(index - 1);
        self.set_github_activity_extra_usernames(extra);
        true
    }

    u32_settings! {
        github_activity_refresh_minutes, set_github_activity_refresh_minutes, minutes, "GitHubActivityRefreshMinutes", 5, 5, 60;
    }

    bool_settings! {
        github_activity_review_alerts, set_github_activity_review_alerts, enabled, "GitHubActivityReviewAlerts", true;
    }

    pub fn github_activity_credential_revision(&self) -> u32 {
        self.extra_u32_clamped("GitHubActivityCredentialRevision", 0, 0, u32::MAX)
    }

    pub fn mark_github_activity_credentials_changed(&mut self) {
        self.set_extra_u32_clamped(
            "GitHubActivityCredentialRevision",
            self.github_activity_credential_revision().wrapping_add(1),
            0,
            u32::MAX,
        );
    }

    // ---- Email widget ----

    pub fn email_client_id(&self) -> String {
        self.custom_email_client_id()
            .or_else(|| {
                option_env!("OPENTASKBAR_MS_CLIENT_ID").and_then(normalized_microsoft_client_id)
            })
            .unwrap_or_default()
    }

    pub fn custom_email_client_id(&self) -> Option<String> {
        self.extra_str("EmailClientId")
            .and_then(normalized_microsoft_client_id)
    }

    pub fn set_email_client_id(&mut self, client_id: String) {
        if let Some(client_id) = normalized_microsoft_client_id(&client_id) {
            self.set_extra_string("EmailClientId", client_id);
        }
    }

    pub fn clear_email_client_id(&mut self) {
        self.extra.remove("EmailClientId");
    }

    pub fn google_email_client_id(&self) -> String {
        self.custom_google_email_client_id()
            .or_else(|| {
                option_env!("OPENTASKBAR_GOOGLE_CLIENT_ID").and_then(normalized_google_client_id)
            })
            .unwrap_or_default()
    }

    pub fn custom_google_email_client_id(&self) -> Option<String> {
        self.extra_str("GoogleClientId")
            .and_then(normalized_google_client_id)
    }

    pub fn set_google_email_client_id(&mut self, client_id: String) {
        if let Some(client_id) = normalized_google_client_id(&client_id) {
            self.set_extra_string("GoogleClientId", client_id);
        }
    }

    pub fn clear_google_email_client_id(&mut self) {
        self.extra.remove("GoogleClientId");
    }

    u32_settings! {
        email_refresh_minutes, set_email_refresh_minutes, minutes, "EmailRefreshMinutes", 5, 5, 60;
    }

    pub fn email_credential_revision(&self) -> u32 {
        self.extra_u32_clamped("EmailCredentialRevision", 0, 0, u32::MAX)
    }

    pub fn mark_email_credentials_changed(&mut self) {
        self.set_extra_u32_clamped(
            "EmailCredentialRevision",
            self.email_credential_revision().wrapping_add(1),
            0,
            u32::MAX,
        );
    }

    /// Connected accounts taken off the dock, as the opaque keys of the email widget.
    /// The accounts themselves stay connected.
    pub fn hidden_email_accounts(&self) -> Vec<String> {
        self.extra_string_list("EmailHiddenAccounts")
    }

    pub fn set_hidden_email_accounts(&mut self, keys: Vec<String>) {
        self.set_extra_string_list("EmailHiddenAccounts", keys);
    }

    // ---- URI / deep-link enablement ----
    //
    // One cross-channel preference ("UriProtocolEnabled", default on) that
    // gates *honouring* `opentaskbar://` invocations. It exists in both
    // channels identically: in unpackaged builds it complements the HKCU
    // registration toggle, and in packaged builds, where the manifest
    // registration cannot be withdrawn at runtime, it is the supported
    // way for the user to disable deep-link activation. Registration and
    // enablement are separate concepts; this flag controls enablement.

    bool_settings! {
        #[doc = " Whether `opentaskbar://` deep links are honoured. Default: enabled."] uri_protocol_enabled, set_uri_protocol_enabled, enabled, "UriProtocolEnabled", true;
    }

    // ---- N3 Clipboard History ----

    bool_settings! {
        clipboard_history_enabled, set_clipboard_history_enabled, enabled, "ClipboardHistoryEnabled", false;
    }

    usize_settings! {
        clipboard_max_items, set_clipboard_max_items, max_items, "ClipboardMaxItems", 50, 5, 50;
    }

    u32_settings! {
        clipboard_retention_days, set_clipboard_retention_days, days, "ClipboardRetentionDays", 7, 1, 30;
    }

    pub fn clipboard_excluded_apps(&self) -> Vec<String> {
        self.extra_string_list("ClipboardExcludedApps")
            .into_iter()
            .filter(|name| valid_clipboard_executable_name(name))
            .take(64)
            .collect()
    }

    pub fn set_clipboard_excluded_apps(&mut self, apps: Vec<String>) {
        self.set_extra_string_list(
            "ClipboardExcludedApps",
            apps.into_iter()
                .filter(|name| valid_clipboard_executable_name(name))
                .take(64)
                .collect(),
        );
    }

    // ---- N6 Media Waveform & Lyrics ----

    bool_settings! {
        media_waveform_enabled, set_media_waveform_enabled, enabled, "MediaWaveformEnabled", true;
        media_lyrics_enabled, set_media_lyrics_enabled, enabled, "MediaLyricsEnabled", false;
        media_lyrics_pill_enabled, set_media_lyrics_pill_enabled, enabled, "MediaLyricsPillEnabled", true;
    }

    // ---- Media Adaptive Ambient Background ----

    pub const MEDIA_ANIMATION_SPEED_MIN: f64 = 0.25;
    pub const MEDIA_ANIMATION_SPEED_MAX: f64 = 3.0;
    pub const MEDIA_ANIMATION_SPEED_STEP: f64 = 0.25;
    pub const MEDIA_ANIMATION_SPEED_DEFAULT: f64 = 3.0;
    pub const MEDIA_COLOR_INTENSITY_MIN: u32 = 0;
    pub const MEDIA_COLOR_INTENSITY_MAX: u32 = 100;
    pub const MEDIA_COLOR_INTENSITY_STEP: u32 = 5;
    pub const MEDIA_COLOR_INTENSITY_DEFAULT: u32 = 100;

    /// Clamps and snaps animation speed to `[0.25, 3.0]` in `0.25` increments, defaulting to `3.0`.
    pub fn normalize_media_animation_speed(raw: f64) -> f64 {
        if !raw.is_finite() {
            return Self::MEDIA_ANIMATION_SPEED_DEFAULT;
        }
        let clamped = raw.clamp(
            Self::MEDIA_ANIMATION_SPEED_MIN,
            Self::MEDIA_ANIMATION_SPEED_MAX,
        );
        let steps = (clamped / Self::MEDIA_ANIMATION_SPEED_STEP).round();
        (steps * Self::MEDIA_ANIMATION_SPEED_STEP).clamp(
            Self::MEDIA_ANIMATION_SPEED_MIN,
            Self::MEDIA_ANIMATION_SPEED_MAX,
        )
    }

    /// Clamps and snaps color intensity to `0..=100` in `5%` increments, defaulting to `100`.
    pub fn normalize_media_color_intensity(raw: i64) -> u32 {
        let clamped = raw.clamp(
            i64::from(Self::MEDIA_COLOR_INTENSITY_MIN),
            i64::from(Self::MEDIA_COLOR_INTENSITY_MAX),
        ) as u32;
        let step = Self::MEDIA_COLOR_INTENSITY_STEP;
        let snapped = ((clamped + step / 2) / step) * step;
        snapped.clamp(
            Self::MEDIA_COLOR_INTENSITY_MIN,
            Self::MEDIA_COLOR_INTENSITY_MAX,
        )
    }

    bool_settings! {
        media_adaptive_background_enabled, set_media_adaptive_background_enabled, enabled, "MediaAdaptiveBackgroundEnabled", true;
        media_animated_gradient_enabled, set_media_animated_gradient_enabled, enabled, "MediaAnimatedGradientEnabled", true;
    }

    pub fn media_animation_speed(&self) -> f64 {
        match self.extra.get("MediaAnimationSpeed") {
            Some(serde_json::Value::Number(n)) => n.as_f64().map_or(
                Self::MEDIA_ANIMATION_SPEED_DEFAULT,
                Self::normalize_media_animation_speed,
            ),
            Some(serde_json::Value::String(s)) => {
                s.trim().trim_end_matches(['x', 'X']).parse::<f64>().map_or(
                    Self::MEDIA_ANIMATION_SPEED_DEFAULT,
                    Self::normalize_media_animation_speed,
                )
            }
            _ => Self::MEDIA_ANIMATION_SPEED_DEFAULT,
        }
    }

    pub fn set_media_animation_speed(&mut self, speed: f64) {
        let normalized = Self::normalize_media_animation_speed(speed);
        self.extra.insert(
            "MediaAnimationSpeed".to_owned(),
            serde_json::json!(normalized),
        );
    }

    pub fn media_color_intensity(&self) -> u32 {
        match self.extra.get("MediaColorIntensity") {
            Some(serde_json::Value::Number(n)) => n
                .as_i64()
                .or_else(|| {
                    n.as_f64()
                        .filter(|v| v.is_finite())
                        .map(|v| v.round() as i64)
                })
                .map_or(
                    Self::MEDIA_COLOR_INTENSITY_DEFAULT,
                    Self::normalize_media_color_intensity,
                ),
            Some(serde_json::Value::String(s)) => s
                .trim()
                .trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| v.round() as i64)
                .map_or(
                    Self::MEDIA_COLOR_INTENSITY_DEFAULT,
                    Self::normalize_media_color_intensity,
                ),
            _ => Self::MEDIA_COLOR_INTENSITY_DEFAULT,
        }
    }

    pub fn set_media_color_intensity(&mut self, intensity: u32) {
        let normalized = Self::normalize_media_color_intensity(i64::from(intensity));
        self.extra.insert(
            "MediaColorIntensity".to_owned(),
            serde_json::json!(normalized),
        );
    }

    bool_settings! {
        media_pause_animation_when_idle, set_media_pause_animation_when_idle, pause, "MediaPauseAnimationWhenIdle", true;
    }

    /// Resets Media widget adaptive ambient background preferences to their factory defaults
    /// (`Adaptive background = true`, `Animated gradient = true`, `Speed = 3x`,
    /// `Intensity = 100%`, `Pause when idle = true`).
    pub fn reset_media_ambient_settings(&mut self) {
        self.extra.remove("MediaAdaptiveBackgroundEnabled");
        self.extra.remove("MediaAnimatedGradientEnabled");
        self.extra.remove("MediaAnimationSpeed");
        self.extra.remove("MediaColorIntensity");
        self.extra.remove("MediaPauseAnimationWhenIdle");
    }

    // ---- N9 Privacy Dots, Quick Power & Multi-Hotkey Conflict Detection ----

    bool_settings! {
        privacy_indicators_enabled, set_privacy_indicators_enabled, enabled, "PrivacyIndicatorsEnabled", true;
        quick_power_actions_enabled, set_quick_power_actions_enabled, enabled, "QuickPowerActionsEnabled", true;
    }

    /// Whether each widget keeps its own density instead of inheriting the global mode.
    /// Existing settings with per-widget overrides default to per-widget so upgrades keep
    /// their configured layout.
    pub fn widget_density_per_widget(&self) -> bool {
        self.extra_bool(
            "WidgetDensityPerWidget",
            !self.widget_density_overrides.is_empty(),
        )
    }

    pub fn set_widget_density_per_widget(&mut self, enabled: bool) {
        self.set_extra_bool("WidgetDensityPerWidget", enabled);
    }

    string_settings! {
        island_toggle_hotkey, set_island_toggle_hotkey, hotkey, "IslandToggleHotkey";
    }

    pub fn extra_hotkey_binding(&self, key: &str) -> Option<crate::hotkey::HotkeyBinding> {
        let raw = self.extra.get(key).and_then(Value::as_str)?.trim();
        if is_disabled_hotkey(raw) {
            return None;
        }
        HotkeyBinding::try_parse(raw)
    }

    pub fn detect_hotkey_conflicts(&self) -> Vec<(String, String)> {
        let slots: [(&str, Option<HotkeyBinding>); 3] = [
            ("LauncherHotkey", self.launcher_binding()),
            ("DockHotkey", self.dock_binding()),
            (
                "IslandToggleHotkey",
                self.extra_hotkey_binding("IslandToggleHotkey"),
            ),
        ];
        let mut conflicts = Vec::new();
        for i in 0..slots.len() {
            for j in (i + 1)..slots.len() {
                if HotkeyBinding::equals_binding(slots[i].1.as_ref(), slots[j].1.as_ref()) {
                    conflicts.push((slots[i].0.to_owned(), slots[j].0.to_owned()));
                }
            }
        }
        conflicts
    }

    // ---- Expanded Wireless Battery Controls ----

    bool_settings! {
        wireless_multi_brand_enabled, set_wireless_multi_brand_enabled, enabled, "WirelessMultiBrandEnabled", true;
    }

    string_list_settings! {
        wireless_disabled_vendors, set_wireless_disabled_vendors, v, "WirelessDisabledVendors";
    }

    // ---- Brightness Widget (Monitorian-style multi-monitor brightness) ----

    pub const BRIGHTNESS_UNISON_SETTING: &str = "BrightnessUnison";
    pub const BRIGHTNESS_SHOW_PERCENT_SETTING: &str = "BrightnessShowPercent";
    pub const BRIGHTNESS_WHEEL_ENABLED_SETTING: &str = "BrightnessWheelEnabled";
    pub const BRIGHTNESS_WHEEL_STEP_SETTING: &str = "BrightnessWheelStep";
    pub const BRIGHTNESS_WHEEL_STEP_MIN: u32 = 1;
    pub const BRIGHTNESS_WHEEL_STEP_MAX: u32 = 10;
    pub const BRIGHTNESS_WHEEL_STEP_DEFAULT: u32 = 5;

    /// True when every supported monitor moves together (slider drags and wheel steps).
    pub fn brightness_unison(&self) -> bool {
        self.extra_bool(Self::BRIGHTNESS_UNISON_SETTING, false)
    }

    pub fn set_brightness_unison(&mut self, unison: bool) {
        self.set_extra_bool(Self::BRIGHTNESS_UNISON_SETTING, unison);
    }

    /// Mirrors `BrightnessShowPercent`: the dock chip shows `75%` next to the sun icon,
    /// or a centered icon-only pill when disabled.
    pub fn brightness_show_percent(&self) -> bool {
        self.extra_bool(Self::BRIGHTNESS_SHOW_PERCENT_SETTING, true)
    }

    pub fn set_brightness_show_percent(&mut self, show_percent: bool) {
        self.set_extra_bool(Self::BRIGHTNESS_SHOW_PERCENT_SETTING, show_percent);
    }

    pub fn brightness_wheel_enabled(&self) -> bool {
        self.extra_bool(Self::BRIGHTNESS_WHEEL_ENABLED_SETTING, true)
    }

    pub fn set_brightness_wheel_enabled(&mut self, enabled: bool) {
        self.set_extra_bool(Self::BRIGHTNESS_WHEEL_ENABLED_SETTING, enabled);
    }

    /// Wheel step in percent, clamped to `1..=10` with a default of `5`.
    pub fn brightness_wheel_step(&self) -> u32 {
        self.extra_u32_clamped(
            Self::BRIGHTNESS_WHEEL_STEP_SETTING,
            Self::BRIGHTNESS_WHEEL_STEP_DEFAULT,
            Self::BRIGHTNESS_WHEEL_STEP_MIN,
            Self::BRIGHTNESS_WHEEL_STEP_MAX,
        )
    }

    pub fn set_brightness_wheel_step(&mut self, step: u32) {
        self.set_extra_u32_clamped(
            Self::BRIGHTNESS_WHEEL_STEP_SETTING,
            step,
            Self::BRIGHTNESS_WHEEL_STEP_MIN,
            Self::BRIGHTNESS_WHEEL_STEP_MAX,
        );
    }

    // ---- Screen Time Widget (local foreground app usage tracker) ----

    pub const SCREEN_TIME_TRACKING_SETTING: &str = "ScreenTimeTrackingEnabled";
    pub const SCREEN_TIME_STYLE_SETTING: &str = "ScreenTimeChipStyle";
    pub const SCREEN_TIME_DAILY_GOAL_SECS_SETTING: &str = "ScreenTimeDailyGoalSecs";
    pub const SCREEN_TIME_DURATION_FORMAT_SETTING: &str = "ScreenTimeDurationFormat";

    pub const SCREEN_TIME_DAILY_GOAL_DEFAULT_SECS: u32 = 6 * 3600;
    pub const SCREEN_TIME_DAILY_GOAL_MIN_SECS: u32 = 3600;
    pub const SCREEN_TIME_DAILY_GOAL_MAX_SECS: u32 = 24 * 3600;
    pub const SCREEN_TIME_DAILY_GOAL_PRESETS: [u32; 5] =
        [4 * 3600, 6 * 3600, 8 * 3600, 10 * 3600, 12 * 3600];

    /// Whether local foreground app usage tracking is active while the widget is enabled.
    pub fn screen_time_tracking_enabled(&self) -> bool {
        self.extra_bool(Self::SCREEN_TIME_TRACKING_SETTING, true)
    }

    pub fn set_screen_time_tracking_enabled(&mut self, enabled: bool) {
        self.set_extra_bool(Self::SCREEN_TIME_TRACKING_SETTING, enabled);
    }

    /// Dock chip appearance style for Screen Time (defaults to [`ScreenTimeChipStyle::AppStack`]).
    pub fn screen_time_chip_style(&self) -> ScreenTimeChipStyle {
        self.extra
            .get(Self::SCREEN_TIME_STYLE_SETTING)
            .and_then(Value::as_str)
            .map(ScreenTimeChipStyle::from_str_sanitized)
            .unwrap_or_default()
    }

    pub fn set_screen_time_chip_style(&mut self, style: ScreenTimeChipStyle) {
        self.extra.insert(
            Self::SCREEN_TIME_STYLE_SETTING.to_owned(),
            Value::String(style.as_str().to_owned()),
        );
    }

    /// Daily screen time goal in seconds for goal-ring, remaining, and focus-capsule views.
    pub fn screen_time_daily_goal_secs(&self) -> u32 {
        self.extra_u32_clamped(
            Self::SCREEN_TIME_DAILY_GOAL_SECS_SETTING,
            Self::SCREEN_TIME_DAILY_GOAL_DEFAULT_SECS,
            Self::SCREEN_TIME_DAILY_GOAL_MIN_SECS,
            Self::SCREEN_TIME_DAILY_GOAL_MAX_SECS,
        )
    }

    pub fn set_screen_time_daily_goal_secs(&mut self, secs: u32) {
        self.set_extra_u32_clamped(
            Self::SCREEN_TIME_DAILY_GOAL_SECS_SETTING,
            secs,
            Self::SCREEN_TIME_DAILY_GOAL_MIN_SECS,
            Self::SCREEN_TIME_DAILY_GOAL_MAX_SECS,
        );
    }

    /// Duration display format on the Screen Time taskbar chip (defaults to [`ScreenTimeDurationFormat::Short`]).
    pub fn screen_time_duration_format(&self) -> ScreenTimeDurationFormat {
        self.extra
            .get(Self::SCREEN_TIME_DURATION_FORMAT_SETTING)
            .and_then(Value::as_str)
            .map(ScreenTimeDurationFormat::from_str_sanitized)
            .unwrap_or_default()
    }

    pub fn set_screen_time_duration_format(&mut self, format: ScreenTimeDurationFormat) {
        self.extra.insert(
            Self::SCREEN_TIME_DURATION_FORMAT_SETTING.to_owned(),
            Value::String(format.as_str().to_owned()),
        );
    }

    pub fn is_widget_enabled(&self, id: &str) -> bool {
        let id = widget_comparison_id(id);
        // `WidgetCoordinator.Apply` deactivates every widget while Focus Mode is on. Clock and
        // Focus stay available in this port because the focus timer is the mode's visible control.
        if self.focus_mode && !id.eq_ignore_ascii_case("Focus") && !id.eq_ignore_ascii_case("Clock")
        {
            return false;
        }
        if id.eq_ignore_ascii_case("Clock") && self.show_clock_widget {
            return true;
        }
        if id.eq_ignore_ascii_case("SystemStats") && self.show_system_stats_widget {
            return true;
        }
        // Compare canonical IDs so files written by older port builds (lowercase/snake_case) and
        // files written by reference (PascalCase) both resolve to the same widget.
        self.enabled_widgets
            .iter()
            .any(|w| widget_comparison_id(w).eq_ignore_ascii_case(id))
    }

    pub fn set_widget_enabled(&mut self, id: &str, enabled: bool) {
        let id = canonical_widget_setting_id(id);
        if id.eq_ignore_ascii_case("Clock") {
            self.show_clock_widget = enabled;
        }
        if id.eq_ignore_ascii_case("SystemStats") {
            self.show_system_stats_widget = enabled;
        }
        let is_same = |w: &String| canonical_widget_setting_id(w).eq_ignore_ascii_case(&id);
        if enabled {
            // Adding the Email widget again brings every connected account back.
            if id.eq_ignore_ascii_case("Email") {
                self.set_hidden_email_accounts(Vec::new());
            }
            if !self.enabled_widgets.iter().any(is_same) {
                self.enabled_widgets.push(id.clone());
            }
            // reference keeps a widget installed when only its switch is turned off, so enabling one
            // must also add it to `InstalledWidgets` or the next `Validate()` rejects the file
            // and `load_from()` resets every setting to defaults.
            if !self.installed_widgets.iter().any(is_same) {
                self.installed_widgets.push(id.clone());
            }
        } else {
            self.enabled_widgets.retain(|w| !is_same(w));
        }
    }
}

fn normalized_currency_code(value: &str) -> Option<String> {
    let code = value.trim();
    (code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .then(|| code.to_ascii_uppercase())
}

/// Upper bound of currency pairs (primary included), and so of currency dock chips.
pub const MAX_CURRENCY_PAIRS: usize = 6;

/// Upper bounds of Weather / Prayer locations (primary included).
pub const MAX_WEATHER_LOCATIONS: usize = 4;
pub const MAX_PRAYER_LOCATIONS: usize = 4;

/// Deterministic instance slug: lowercase, keep `[a-z0-9_]`, collapse every
/// other run to one `_`, trim `_`. Non-ASCII names with no ASCII letters
/// slugify to empty; callers fall back to a positional slug.
pub fn location_slug(text: &str) -> String {
    let mut slug = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            // Keep only the ASCII part of the lowercase form (e.g. `İ` -> `i`,
            // its combining dot is dropped rather than becoming a separator).
            for lower in ch.to_lowercase() {
                if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
                    slug.push(lower);
                }
            }
        } else if ch == '_' {
            if !slug.is_empty() && !slug.ends_with('_') {
                slug.push('_');
            }
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    slug.trim_matches('_').to_owned()
}

/// Splits `weather@<slug>` / `prayer@<slug>` (also any `@` instance) into
/// `(base, slug)`; `None` for a plain ID without `@`.
pub fn split_location_instance(id: &str) -> Option<(&str, &str)> {
    let (base, slug) = id.trim().split_once('@')?;
    (!base.is_empty() && !slug.trim().is_empty()).then_some((base, slug.trim()))
}

pub(crate) fn weather_instance_id_at(city: &str, position: usize) -> String {
    let slug = location_slug(city);
    let slug = if slug.is_empty() {
        format!("weather_{}", position + 1)
    } else {
        slug
    };
    format!("weather@{slug}")
}

pub(crate) fn prayer_instance_id_at(country: &str, city: &str, position: usize) -> String {
    let slug = location_slug(&format!("{}_{}", country.trim(), city.trim()));
    let slug = if slug.is_empty() {
        format!("prayer_{}", position + 1)
    } else {
        slug
    };
    format!("prayer@{slug}")
}

fn parse_prayer_location_token(token: &str) -> Option<(String, String)> {
    let (country, city) = token.trim().split_once('|')?;
    let country = country.trim();
    let city = city.trim();
    (country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()) && !city.is_empty())
        .then(|| (country.to_ascii_uppercase(), city.to_owned()))
}

const CURRENCY_INSTANCE_PREFIX: &str = "currency:";

/// Dock widget ID of an additional currency pair, e.g. `currency:EUR-TRY`.
///
/// These IDs exist only at runtime and in `DockItemOrder` tokens; the enabled/installed
/// widget lists keep the single catalog ID `Currency`, so validation is unchanged.
pub fn currency_instance_id(base: &str, quote: &str) -> String {
    format!(
        "{CURRENCY_INSTANCE_PREFIX}{}-{}",
        base.trim().to_ascii_uppercase(),
        quote.trim().to_ascii_uppercase()
    )
}

/// Parses `currency:<BASE>-<QUOTE>` (prefix ASCII case-insensitive) into an upper-case pair.
pub fn parse_currency_instance_id(id: &str) -> Option<(String, String)> {
    let id = id.trim();
    let rest = id
        .get(..CURRENCY_INSTANCE_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(CURRENCY_INSTANCE_PREFIX))
        .and_then(|_| id.get(CURRENCY_INSTANCE_PREFIX.len()..))?;
    parse_currency_pair_token(rest)
}

/// Parses a persisted `BASE-QUOTE` token.
fn parse_currency_pair_token(token: &str) -> Option<(String, String)> {
    let (base, quote) = token.trim().split_once('-')?;
    let base = normalized_currency_code(base)?;
    let quote = normalized_currency_code(quote)?;
    (base != quote).then_some((base, quote))
}

const MARKETS_INSTANCE_PREFIX: &str = "markets:";
const CRYPTO_INSTANCE_PREFIX: &str = "crypto:";
const STOCK_MARKET_INSTANCE_PREFIX: &str = "stockmarket:";

/// Parses `markets:<SYMBOL>` (prefix ASCII case-insensitive) into an upper-case symbol.
pub fn parse_markets_instance_id(id: &str) -> Option<String> {
    let id = id.trim();
    let rest = id
        .get(..MARKETS_INSTANCE_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(MARKETS_INSTANCE_PREFIX))
        .and_then(|_| id.get(MARKETS_INSTANCE_PREFIX.len()..))?;
    normalized_market_symbol(rest)
}

/// Dock widget ID of an additional Crypto symbol, e.g. `crypto:ETH`.
pub fn crypto_instance_id(symbol: &str) -> String {
    let normalized =
        normalized_crypto_symbol(symbol).unwrap_or_else(|| symbol.trim().to_ascii_uppercase());
    format!("{CRYPTO_INSTANCE_PREFIX}{normalized}")
}

/// Parses `crypto:<SYMBOL>` (prefix ASCII case-insensitive) into an upper-case symbol.
pub fn parse_crypto_instance_id(id: &str) -> Option<String> {
    let id = id.trim();
    let rest = id
        .get(..CRYPTO_INSTANCE_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(CRYPTO_INSTANCE_PREFIX))
        .and_then(|_| id.get(CRYPTO_INSTANCE_PREFIX.len()..))?;
    normalized_crypto_symbol(rest)
}

/// Dock widget ID of an additional Stock Market symbol, e.g. `stockmarket:NVDA`.
pub fn stock_market_instance_id(symbol: &str) -> String {
    let normalized =
        normalized_stock_symbol(symbol).unwrap_or_else(|| symbol.trim().to_ascii_uppercase());
    format!("{STOCK_MARKET_INSTANCE_PREFIX}{normalized}")
}

/// Parses `stockmarket:<SYMBOL>` (prefix ASCII case-insensitive) into an upper-case symbol.
pub fn parse_stock_market_instance_id(id: &str) -> Option<String> {
    let id = id.trim();
    let rest = id
        .get(..STOCK_MARKET_INSTANCE_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(STOCK_MARKET_INSTANCE_PREFIX))
        .and_then(|_| id.get(STOCK_MARKET_INSTANCE_PREFIX.len()..))?;
    normalized_stock_symbol(rest)
}

pub fn normalized_market_symbol(value: &str) -> Option<String> {
    let compact: String = value
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (!compact.is_empty() && compact.len() <= 16).then_some(compact)
}

pub fn normalized_crypto_symbol(value: &str) -> Option<String> {
    let symbol = value.trim().to_ascii_uppercase();
    (!symbol.is_empty()
        && symbol.len() <= 16
        && symbol.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then_some(symbol)
}

pub fn normalized_crypto_quote(value: &str) -> Option<String> {
    let quote = value.trim().to_ascii_uppercase();
    ((2..=8).contains(&quote.len()) && quote.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .then_some(quote)
}

pub fn normalized_stock_symbol(value: &str) -> Option<String> {
    let symbol = value.trim().to_ascii_uppercase();
    (!symbol.is_empty()
        && symbol.len() <= 10
        && symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')))
    .then_some(symbol)
}

pub fn normalized_github_repository(value: &str) -> Option<String> {
    let value = value.trim();
    let path = [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "http://www.github.com/",
        "github.com/",
        "www.github.com/",
        "git@github.com:",
    ]
    .iter()
    .find_map(|prefix| {
        let (head, tail) = value.split_at_checked(prefix.len())?;
        head.eq_ignore_ascii_case(prefix).then_some(tail)
    })
    .unwrap_or(value);
    let path = path.strip_suffix('/').unwrap_or(path);
    let repository = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = repository.split_once('/')?;
    let valid_segment = |segment: &str, max_len: usize| {
        !segment.is_empty()
            && segment.len() <= max_len
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    (repository.len() <= 140
        && !name.contains('/')
        && valid_segment(owner, 39)
        && valid_segment(name, 100))
    .then(|| repository.to_owned())
}

pub const MAX_GITHUB_ACTIVITY_REPOSITORIES: usize = 20;

pub fn normalized_github_repositories(values: &[String]) -> Vec<String> {
    let mut repositories = Vec::new();
    for value in values {
        let Some(repository) = normalized_github_repository(value) else {
            continue;
        };
        if repositories
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&repository))
        {
            continue;
        }
        repositories.push(repository);
        if repositories.len() == MAX_GITHUB_ACTIVITY_REPOSITORIES {
            break;
        }
    }
    repositories
}

/// Total Git Status instances (primary repository + extras) shown as dock chips.
pub const MAX_GIT_STATUS_INSTANCES: usize = 4;
/// Total GitHub Activity instances (primary account + extra usernames) shown as dock chips.
pub const MAX_GITHUB_ACTIVITY_INSTANCES: usize = 4;

fn normalized_git_status_extra_repo_paths(values: &[String], primary: &str) -> Vec<String> {
    let primary = primary.trim();
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let path = value.trim();
        if path.is_empty()
            || path.eq_ignore_ascii_case(primary)
            || out
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(path))
        {
            continue;
        }
        out.push(path.to_owned());
        if out.len() + 1 >= MAX_GIT_STATUS_INSTANCES {
            break;
        }
    }
    out
}

/// GitHub login rules: 1-39 ASCII alphanumerics/hyphens, no leading/trailing hyphen.
pub fn normalized_github_username(value: &str) -> Option<String> {
    let username = value
        .trim()
        .strip_prefix('@')
        .unwrap_or_else(|| value.trim());
    (!username.is_empty()
        && username.len() <= 39
        && !username.starts_with('-')
        && !username.ends_with('-')
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then(|| username.to_owned())
}

pub fn normalized_github_usernames(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let Some(username) = normalized_github_username(value) else {
            continue;
        };
        if out
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&username))
        {
            continue;
        }
        out.push(username);
        if out.len() + 1 >= MAX_GITHUB_ACTIVITY_INSTANCES {
            break;
        }
    }
    out
}

fn parse_indexed_instance_id(id: &str, base: &str) -> Option<usize> {
    let (prefix, index) = id.trim().split_once(':')?;
    if !prefix.eq_ignore_ascii_case(base) {
        return None;
    }
    match index.trim().parse::<usize>() {
        Ok(value @ 1..) => Some(value),
        _ => None,
    }
}

/// Parses an additional Git Status chip id (`gitstatus:1`, ...); indexes are
/// 1-based over the extra repo list (the plain `gitstatus` chip is index 0).
pub fn parse_git_status_instance_id(id: &str) -> Option<usize> {
    parse_indexed_instance_id(id, "gitstatus")
}

/// Parses an additional GitHub Activity chip id (`githubactivity:1`, ...).
pub fn parse_github_activity_instance_id(id: &str) -> Option<usize> {
    parse_indexed_instance_id(id, "githubactivity")
}

pub fn normalized_microsoft_client_id(value: &str) -> Option<String> {
    let id = value.trim();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    Some(id.to_ascii_lowercase())
}

/// Google OAuth client ids end in `.apps.googleusercontent.com`; the local part
/// is the numeric/project prefix Google issued. Anything else cannot be a
/// Gmail client id and is rejected rather than stored.
pub fn normalized_google_client_id(value: &str) -> Option<String> {
    let id = value.trim();
    let prefix = id.strip_suffix(".apps.googleusercontent.com")?;
    if prefix.is_empty()
        || prefix.len() > 128
        || !prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(id.to_owned())
}

/// Supported global stock exchanges: `(exchange_code, yahoo_symbol_suffix)`.
/// US exchanges use an empty suffix and may also use MarketData.app when an API key is configured.
pub const STOCK_EXCHANGES: &[(&str, &str)] = &[
    // United States
    ("NASDAQ", ""),
    ("NYSE", ""),
    ("NYSE ARCA", ""),
    ("NYSE AMERICAN", ""),
    // Turkey
    ("BIST", ".IS"),
    // Europe
    ("LSE", ".L"),
    ("XETRA", ".DE"),
    ("EURONEXT PARIS", ".PA"),
    ("EURONEXT AMSTERDAM", ".AS"),
    ("EURONEXT BRUSSELS", ".BR"),
    ("EURONEXT LISBON", ".LS"),
    ("SIX", ".SW"),
    ("BME", ".MC"),
    ("BIT", ".MI"),
    ("OMX STOCKHOLM", ".ST"),
    ("OMX COPENHAGEN", ".CO"),
    ("OMX HELSINKI", ".HE"),
    ("OSLO", ".OL"),
    ("WSE", ".WA"),
    ("VIENNA", ".VI"),
    ("ATHEX", ".AT"),
    ("PRAGUE", ".PR"),
    // Asia-Pacific
    ("TSE", ".T"),
    ("HKEX", ".HK"),
    ("SSE", ".SS"),
    ("SZSE", ".SZ"),
    ("KRX", ".KS"),
    ("KOSDAQ", ".KQ"),
    ("TWSE", ".TW"),
    ("NSE", ".NS"),
    ("BSE", ".BO"),
    ("SGX", ".SI"),
    ("ASX", ".AX"),
    ("NZX", ".NZ"),
    ("IDX", ".JK"),
    ("SET", ".BK"),
    ("BURSA", ".KL"),
    // Americas (ex-US) & Middle East / Africa
    ("TSX", ".TO"),
    ("TSXV", ".V"),
    ("B3", ".SA"),
    ("BMV", ".MX"),
    ("TADAWUL", ".SR"),
    ("TASE", ".TA"),
    ("JSE", ".JO"),
];

#[must_use]
pub fn stock_exchange_yahoo_suffix(exchange: &str) -> &'static str {
    let normalized = exchange.trim().to_ascii_uppercase();
    STOCK_EXCHANGES
        .iter()
        .find(|(code, _)| *code == normalized)
        .map_or("", |(_, suffix)| *suffix)
}

#[must_use]
pub fn is_us_stock_exchange(exchange: &str) -> bool {
    let normalized = exchange.trim().to_ascii_uppercase();
    matches!(
        normalized.as_str(),
        "NASDAQ" | "NYSE" | "NYSE ARCA" | "NYSE AMERICAN"
    )
}

fn normalized_stock_exchange(value: &str) -> Option<String> {
    let exchange = value.trim().to_ascii_uppercase();
    STOCK_EXCHANGES
        .iter()
        .any(|(code, _)| *code == exchange)
        .then_some(exchange)
}

fn valid_clipboard_executable_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.chars().count() <= 260
        && !name.chars().any(char::is_control)
        && !name.contains('/')
        && !name.contains('\\')
}

impl DockSettings {
    /// Corner radius in DIPs.
    pub fn corner_radius_dips(&self) -> f32 {
        match self.dock_corner_radius {
            Some(r) => r.clamp(0, 32) as f32,
            None => match self.size {
                DockSize::ExtraSmall => 11.0,
                DockSize::Small => 14.0,
                DockSize::Compact | DockSize::Unknown => 16.0,
                DockSize::Medium => 18.0,
                DockSize::Large => 20.0,
                DockSize::ExtraLarge => 22.0,
            },
        }
    }

    /// `DockMetrics.For` for the current size/scale/icon-padding settings.
    pub fn size_profile(&self) -> dock_metrics::SizeProfile {
        dock_metrics::for_size(self.size, self.dock_scale, self.dock_icon_padding)
    }

    /// Effective density for a widget: an override (case-insensitive) wins over the global mode.
    pub fn resolve_widget_density(&self, id: &str) -> WidgetDensityMode {
        resolve_widget_density(self, id)
    }

    /// Width multiplier used by widget layout for the resolved density.
    pub fn widget_density_for(&self, id: &str) -> f32 {
        widget_density_for(self, id)
    }

    /// Applies every profile-scoped field at once (`DockProfileService.ApplyProfile`).
    pub fn apply_full_profile(&mut self, profile: &DockProfile) {
        apply_full_profile(self, profile);
    }

    /// Removes the profile identified by `name`, keeping [`Self::active_profile`] consistent.
    ///
    /// `index` is the menu-time position and only a fast path: when the list changed since
    /// the menu was built (a concurrent settings reload), the profile is re-resolved by its
    /// stable name so a shifted neighbour can never be deleted instead. Name matching uses
    /// the same culture-aware key as profile uniqueness validation.
    ///
    /// When the removed profile was active, the profile that slid into the removed slot - or
    /// the last remaining one - becomes active and is returned in
    /// [`ProfileRemoval::Activate`] so the caller can finish applying its own profile fields.
    /// An active name that was already dangling is cleared to the default without applying
    /// an unrelated profile, and with no profiles left the active name is cleared while the
    /// current settings are kept, preserving the user's last state.
    pub fn remove_profile(&mut self, index: usize, name: &str) -> ProfileRemoval {
        let turkish = self.language.trim().to_ascii_lowercase().starts_with("tr");
        let name_key = culture_ignore_case_key(name, turkish);
        let matches_name =
            |profile: &DockProfile| culture_ignore_case_key(&profile.name, turkish) == name_key;
        let index = if self.profiles.get(index).is_some_and(matches_name) {
            index
        } else {
            match self.profiles.iter().position(matches_name) {
                Some(index) => index,
                None => return ProfileRemoval::NotFound,
            }
        };
        let removed = self.profiles.remove(index);
        let Some(active) = self.active_profile.clone() else {
            return ProfileRemoval::Removed;
        };
        let active_key = culture_ignore_case_key(&active, turkish);
        if self
            .profiles
            .iter()
            .any(|profile| culture_ignore_case_key(&profile.name, turkish) == active_key)
        {
            return ProfileRemoval::Removed;
        }
        if culture_ignore_case_key(&removed.name, turkish) != active_key || self.profiles.is_empty()
        {
            // Already dangling (do not activate an unrelated profile) or nothing is left.
            self.active_profile = None;
            return ProfileRemoval::Cleared;
        }
        let fallback = self.profiles[index.min(self.profiles.len() - 1)].clone();
        self.active_profile = Some(fallback.name.clone());
        ProfileRemoval::Activate(Box::new(fallback))
    }
}

/// Outcome of [`DockSettings::remove_profile`].
#[derive(Clone, Debug, PartialEq)]
pub enum ProfileRemoval {
    /// No profile with that identity exists any more.
    NotFound,
    /// A profile was removed; the active profile did not change.
    Removed,
    /// The active profile was removed and this fallback is now active by name. Apply it
    /// through the full profile path to restore fields [`apply_full_profile`] does not map.
    Activate(Box<DockProfile>),
    /// The active profile was removed (or was already dangling) and the active name was
    /// cleared; the current settings are kept.
    Cleared,
}

/// Resolves the dock width in DIPs. `Auto` uses the content-fitted width when one was saved,
/// `Fill` spans the whole monitor, and fixed modes clamp to the reference minimum/maximum.
pub fn effective_width(settings: &DockSettings, monitor_w: f32) -> f32 {
    let extent = monitor_w.max(0.0);
    let maximum = extent.max(dock_metrics::MIN_DOCK_SURFACE_WIDTH);
    match settings.dock_width_mode {
        DockWidthMode::Auto | DockWidthMode::Unknown => settings
            .dock_custom_width_dips
            .filter(|width| width.is_finite() && *width > 0.0)
            .unwrap_or(dock_metrics::MIN_DOCK_SURFACE_WIDTH),
        DockWidthMode::Pixels => {
            (settings.dock_width_pixels as f32).clamp(dock_metrics::MIN_DOCK_SURFACE_WIDTH, maximum)
        }
        DockWidthMode::Percent => {
            let requested = extent * settings.dock_width_percent.clamp(0, 100) as f32 / 100.0;
            requested.clamp(dock_metrics::MIN_DOCK_SURFACE_WIDTH, maximum)
        }
        DockWidthMode::Fill => extent,
    }
}

/// Resolves the thickness of the horizontal bar in DIPs against the default monitor extent.
pub fn effective_height(settings: &DockSettings) -> f32 {
    effective_height_for(settings, dock_metrics::DEFAULT_MONITOR_EXTENT)
}

/// Same as `effective_height` but resolves percentages against a real monitor extent.
pub fn effective_height_for(settings: &DockSettings, extent: f32) -> f32 {
    let minimum = settings.size_profile().surface_height();
    match settings.dock_height_mode {
        DockHeightMode::Auto | DockHeightMode::Fill | DockHeightMode::Unknown => minimum,
        DockHeightMode::Pixels | DockHeightMode::Percent => dock_metrics::resolve_height(
            settings.dock_height_mode,
            settings.dock_height_pixels,
            settings.dock_height_percent,
            extent,
            minimum,
        ),
    }
}

/// External top gap in pixels, resolved against the default monitor extent.
pub fn effective_top_gap(settings: &DockSettings) -> i32 {
    effective_top_gap_for(settings, dock_metrics::DEFAULT_MONITOR_EXTENT)
}

pub fn effective_top_gap_for(settings: &DockSettings, extent: f32) -> i32 {
    dock_metrics::resolve_gap(
        settings.dock_top_gap_unit,
        settings.dock_top_gap_pixels,
        settings.dock_top_gap_percent,
        extent,
    )
    .round()
    .max(0.0) as i32
}

/// External bottom gap in pixels, resolved against the default monitor extent.
pub fn effective_bottom_gap(settings: &DockSettings) -> i32 {
    effective_bottom_gap_for(settings, dock_metrics::DEFAULT_MONITOR_EXTENT)
}

pub fn effective_bottom_gap_for(settings: &DockSettings, extent: f32) -> i32 {
    dock_metrics::resolve_gap(
        settings.dock_bottom_gap_unit,
        settings.dock_bottom_gap_pixels,
        settings.dock_bottom_gap_percent,
        extent,
    )
    .round()
    .max(0.0) as i32
}

/// `WidgetCoordinator.ResolveWidgetDensity`: override first, global mode otherwise.
/// In global-scope mode every widget follows the single global density, while per-widget
/// overrides remain stored for when the user switches back.
pub fn resolve_widget_density(settings: &DockSettings, id: &str) -> WidgetDensityMode {
    if !settings.widget_density_per_widget() {
        return settings.global_widget_density;
    }
    let canonical = canonical_widget_setting_id(id);
    settings
        .widget_density_overrides
        .iter()
        .find(|(key, _)| canonical_widget_setting_id(key) == canonical)
        .map_or(settings.global_widget_density, |(_, mode)| *mode)
}

/// Layout multiplier for a widget: compact cards are 82% of the full width.
pub fn widget_density_for(settings: &DockSettings, id: &str) -> f32 {
    match resolve_widget_density(settings, id) {
        WidgetDensityMode::Compact => 0.82,
        WidgetDensityMode::Auto | WidgetDensityMode::Full | WidgetDensityMode::Unknown => 1.0,
    }
}

/// `DockWidget.ShrinkPriority`: lower values are compacted first when the dock overflows.
/// 100 is the `DockWidget` base value for widgets without a specific priority.
pub fn widget_shrink_priority(id: &str) -> u8 {
    // The dock passes its chip IDs (`stats`, `keyboard`, `aiusage_claude`), which do not
    // compact to the PascalCase setting IDs below; canonicalize first without heap allocation
    // so hot layout passes keep their real priority in O(1) time.
    if let Some(canonical) = canonical_builtin_widget_id(id) {
        return match canonical {
            "Media" => 10,
            "Weather" => 15,
            "Audio" => 18,
            "QuickSettings" => 20,
            "SystemStats" | "NetSpeed" => 30,
            "BluetoothBattery" => 32,
            "Storage" => 35,
            "Battery" => 36,
            "FileShelf" => 38,
            "Clipboard" => 42,
            "Todo" => 46,
            "Focus" => 50,
            "Awake" => 52,
            "DayProgress" | "WeekProgress" | "MonthProgress" | "YearProgress" => 60,
            "KeyboardLayout" => 75,
            "Clock" => 80,
            other if other.starts_with("AiUsage") => 40,
            _ => 100,
        };
    }
    let compact = compact_id(id);
    if compact == "aiusage" || compact.starts_with("aiusage") {
        40
    } else {
        100
    }
}

pub fn canonical_widget_list(ids: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    ids.iter()
        .map(|id| canonical_widget_setting_id(id))
        .filter(|id| seen.insert(ordinal_ignore_case_key(id)))
        .collect()
}

impl DockProfile {
    /// Whether this profile carries every comprehensive field, i.e. it was written by a
    /// full snapshot save rather than an older/partial profile.
    ///
    /// Empty widget lists and `None` custom hotkeys in a full snapshot are explicit
    /// clears; in a partial profile they mean "not captured" and keep the current value.
    pub fn is_full_snapshot(&self) -> bool {
        self.dock_width_mode.is_some()
            && self.dock_width_pixels.is_some()
            && self.dock_width_percent.is_some()
            && self.theme.is_some()
            && self.theme_pack.is_some()
            && self.launcher_hotkey.is_some()
            && self.dock_hotkey.is_some()
    }
}

/// Applies the profile-scoped fields of `profile`.
///
/// A profile whose scoped fields are all unset only activates its name, matching the
/// reference legacy-profile guard. Otherwise `position`, `size` and `auto_hide` always
/// replace the current values and the comprehensive fields follow one of two deliberate
/// modes:
///
/// * A full snapshot ([`DockProfile::is_full_snapshot`], what this app saves) replaces
///   every comprehensive field. Empty widget lists are explicit clears, so applying an
///   empty profile cannot keep the previous profile's widget list, theme or shortcuts.
/// * A partial profile (older builds, hand-edited JSON) merges: a present value replaces
///   the current one and an absent value keeps it. This is the reference merge behavior
///   and preserves settings the profile never captured.
pub fn apply_full_profile(settings: &mut DockSettings, profile: &DockProfile) {
    let legacy = profile.enabled_widgets.is_empty()
        && profile.installed_widgets.is_empty()
        && profile.widget_order.is_empty()
        && profile.dock_item_order.is_empty()
        && profile.dock_width_mode.is_none()
        && profile.dock_width_pixels.is_none()
        && profile.dock_width_percent.is_none()
        && profile.theme.is_none()
        && profile.theme_pack.is_none()
        && profile.launcher_hotkey.is_none()
        && profile.dock_hotkey.is_none()
        && profile.custom_launcher_hotkey.is_none()
        && profile.custom_dock_hotkey.is_none();

    settings.active_profile = Some(profile.name.clone());
    if legacy {
        return;
    }

    let full = profile.is_full_snapshot();
    settings.position = profile.position;
    settings.size = profile.size;
    if full || !profile.enabled_widgets.is_empty() {
        settings.enabled_widgets = canonical_widget_list(&profile.enabled_widgets);
    }
    if full || !profile.installed_widgets.is_empty() {
        let mut installed = canonical_widget_list(&profile.installed_widgets);
        for id in &settings.enabled_widgets {
            if !installed.iter().any(|known| known.eq_ignore_ascii_case(id)) {
                installed.push(id.clone());
            }
        }
        settings.installed_widgets = installed;
    }
    if settings.installed_widgets.is_empty() {
        settings.installed_widgets = settings.enabled_widgets.clone();
    }
    if full || !profile.widget_order.is_empty() {
        settings.widget_order = canonical_widget_list(&profile.widget_order);
    }
    if full || !profile.dock_item_order.is_empty() {
        settings
            .dock_item_order
            .clone_from(&profile.dock_item_order);
    }

    if let Some(mode) = profile.dock_width_mode {
        settings.dock_width_mode = mode;
    }
    if let Some(pixels) = profile.dock_width_pixels {
        settings.dock_width_pixels = pixels;
    }
    if let Some(percent) = profile.dock_width_percent {
        settings.dock_width_percent = percent;
    }
    if let Some(theme) = profile.theme {
        settings.theme = theme;
    }
    // A partial profile without an explicit theme pack keeps the current one; a full
    // snapshot always carries it (possibly empty) and therefore replaces it.
    if let Some(pack) = &profile.theme_pack {
        settings.theme_pack.clone_from(pack);
    }

    let previous_launcher_custom = settings.custom_launcher_hotkey.clone();
    let previous_dock_custom = settings.custom_dock_hotkey.clone();
    if let Some(hotkey) = profile.launcher_hotkey {
        settings.launcher_hotkey = hotkey;
    }
    if let Some(hotkey) = profile.dock_hotkey {
        settings.dock_hotkey = hotkey;
    }
    settings.custom_launcher_hotkey = profile.custom_launcher_hotkey.clone().or_else(|| {
        if profile.launcher_hotkey.is_some() {
            None
        } else {
            previous_launcher_custom
        }
    });
    settings.custom_dock_hotkey = profile.custom_dock_hotkey.clone().or_else(|| {
        if profile.dock_hotkey.is_some() {
            None
        } else {
            previous_dock_custom
        }
    });
    settings.auto_hide = profile.auto_hide;

    repair_widget_lists(
        &mut settings.enabled_widgets,
        &mut settings.installed_widgets,
    );

    // A full snapshot captured the whole widget list, so the legacy `show_*` mirrors
    // (`is_widget_enabled` treats them as overrides) must follow it instead of keeping
    // a widget alive that the profile disabled. Partial profiles leave them untouched.
    if full {
        settings.show_clock_widget = settings
            .enabled_widgets
            .iter()
            .any(|id| canonical_widget_setting_id(id).eq_ignore_ascii_case("Clock"));
        settings.show_system_stats_widget = settings
            .enabled_widgets
            .iter()
            .any(|id| canonical_widget_setting_id(id).eq_ignore_ascii_case("SystemStats"));
    }
}

// ---- Legacy migration (reference DockSettingsStore.NormalizeLegacyJson + Migrate*) ----

#[cfg(test)]
mod media_ambient_settings_tests {
    use super::*;

    #[test]
    fn defaults_and_legacy_config_without_new_keys_use_3x_and_100_percent() {
        let legacy: DockSettings = serde_json::from_str("{}").expect("empty legacy JSON");
        assert!(legacy.media_adaptive_background_enabled());
        assert!(legacy.media_animated_gradient_enabled());
        assert_eq!(legacy.media_animation_speed(), 3.0);
        assert_eq!(legacy.media_color_intensity(), 100);
        assert!(legacy.media_pause_animation_when_idle());
    }

    #[test]
    fn corrupt_and_out_of_range_values_normalize_safely() {
        assert_eq!(DockSettings::normalize_media_animation_speed(f64::NAN), 3.0);
        assert_eq!(DockSettings::normalize_media_animation_speed(-2.0), 0.25);
        assert_eq!(DockSettings::normalize_media_animation_speed(99.0), 3.0);
        assert_eq!(DockSettings::normalize_media_animation_speed(1.37), 1.25);
        assert_eq!(DockSettings::normalize_media_animation_speed(1.38), 1.5);

        assert_eq!(DockSettings::normalize_media_color_intensity(-10), 0);
        assert_eq!(DockSettings::normalize_media_color_intensity(250), 100);
        assert_eq!(DockSettings::normalize_media_color_intensity(42), 40);
        assert_eq!(DockSettings::normalize_media_color_intensity(43), 45);

        let corrupt: DockSettings = serde_json::from_str(
            r#"{"MediaAnimationSpeed":"invalid","MediaColorIntensity":"oops"}"#,
        )
        .expect("corrupt extra values");
        assert_eq!(corrupt.media_animation_speed(), 3.0);
        assert_eq!(corrupt.media_color_intensity(), 100);
    }

    #[test]
    fn media_ambient_settings_round_trip_and_reset() {
        let mut settings = DockSettings::default();
        settings.set_media_adaptive_background_enabled(false);
        settings.set_media_animated_gradient_enabled(false);
        settings.set_media_animation_speed(1.75);
        settings.set_media_color_intensity(65);
        settings.set_media_pause_animation_when_idle(false);

        let json = serde_json::to_string(&settings).expect("serialize settings");
        let loaded: DockSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert!(!loaded.media_adaptive_background_enabled());
        assert!(!loaded.media_animated_gradient_enabled());
        assert_eq!(loaded.media_animation_speed(), 1.75);
        assert_eq!(loaded.media_color_intensity(), 65);
        assert!(!loaded.media_pause_animation_when_idle());

        let mut resettable = loaded;
        resettable.reset_media_ambient_settings();
        assert!(resettable.media_adaptive_background_enabled());
        assert!(resettable.media_animated_gradient_enabled());
        assert_eq!(resettable.media_animation_speed(), 3.0);
        assert_eq!(resettable.media_color_intensity(), 100);
        assert!(resettable.media_pause_animation_when_idle());
    }
}
