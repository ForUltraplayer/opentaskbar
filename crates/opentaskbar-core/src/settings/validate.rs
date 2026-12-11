use crate::settings::*;

pub fn is_finite(value: f64) -> bool {
    value.is_finite()
}

pub fn clock_date_style_name(style: ClockDateStyle) -> &'static str {
    match style {
        ClockDateStyle::DayAndShortDate | ClockDateStyle::Unknown => "DayAndShortDate",
        ClockDateStyle::ShortDateOnly => "ShortDateOnly",
        ClockDateStyle::NumericDate => "NumericDate",
        ClockDateStyle::MonthDayWeekday => "MonthDayWeekday",
        ClockDateStyle::Hidden => "Hidden",
    }
}

pub fn clock_date_format_name(format: ClockDateFormat) -> &'static str {
    match format {
        ClockDateFormat::System | ClockDateFormat::Unknown => "System",
        ClockDateFormat::DdMmYyyy => "DdMmYyyy",
        ClockDateFormat::DdMmYy => "DdMmYy",
        ClockDateFormat::MmDdYyyy => "MmDdYyyy",
        ClockDateFormat::YyyyMmDd => "YyyyMmDd",
        ClockDateFormat::DdMmYyyyDots => "DdMmYyyyDots",
    }
}

pub fn island_visibility_name(mode: DynamicIslandVisibilityMode) -> &'static str {
    match mode {
        DynamicIslandVisibilityMode::Always | DynamicIslandVisibilityMode::Unknown => "Always",
        DynamicIslandVisibilityMode::DesktopOnly => "DesktopOnly",
    }
}

pub fn is_safe_theme_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id.chars().count() <= 120
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        && !id.contains("..")
}

pub fn is_border_valid(thickness: f64, color: Option<&str>) -> bool {
    is_finite(thickness)
        && (0.0..=12.0).contains(&thickness)
        && color.is_none_or(|value| {
            let trimmed = value.trim();
            trimmed.is_empty()
                || (trimmed.starts_with('#')
                    && matches!(trimmed.len(), 7 | 9)
                    && trimmed[1..].bytes().all(|byte| byte.is_ascii_hexdigit()))
        })
}

/// Key used by `StringComparer.OrdinalIgnoreCase` (invariant simple uppercase, no culture).
pub fn ordinal_ignore_case_key(value: &str) -> String {
    culture_ignore_case_key(value, false)
}

pub fn has_duplicates_ignore_case(values: &[String]) -> bool {
    let mut seen = BTreeSet::new();
    values
        .iter()
        .any(|value| !seen.insert(ordinal_ignore_case_key(value)))
}

pub fn has_duplicate_keys_ignore_case<'a>(mut keys: impl Iterator<Item = &'a String>) -> bool {
    let mut seen = BTreeSet::new();
    keys.any(|key| !seen.insert(ordinal_ignore_case_key(key)))
}

/// Key used by `StringComparer.CurrentCultureIgnoreCase`. The full culture table is not
/// available in `core`, so the persisted UI language selects the one casing rule that changes
/// equality decisions: Turkish (`i`/`İ` and `I`/`ı` pairs). Everything else uses invariant
/// uppercase, matching the ordinal comparer reference uses for the remaining settings.
pub fn culture_ignore_case_key(value: &str, turkish: bool) -> String {
    let mut key = String::with_capacity(value.len());
    for c in value.chars() {
        if turkish {
            match c {
                'i' => key.push('\u{0130}'), // Turkish: i -> İ
                'ı' => key.push('I'),        // Turkish: ı -> I
                _ => key.extend(c.to_uppercase()),
            }
        } else {
            key.extend(c.to_uppercase());
        }
    }
    key
}

pub fn contains_blank(values: &[String]) -> bool {
    values.iter().any(|value| value.trim().is_empty())
}

/// Generates a fresh app-group id for a group persisted without one. The value is built
/// from the current time and a process-wide sequence (not derived from the group name,
/// which the merge path already slugifies), and suffixed until it is unique among the
/// ids already present, compared case-insensitively like every other group id.
fn generated_app_group_id(used_ids: &BTreeSet<String>) -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let base = format!("group-{millis}-{sequence}");
    let mut candidate = base.clone();
    let mut suffix = 2usize;
    while used_ids.contains(&ordinal_ignore_case_key(&candidate)) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Aladhan calculation-method ids offered by the Prayer Times widget.
/// `None` in `prayer_method` means auto (resolved from the country code).
pub const PRAYER_METHOD_IDS: [u8; 9] = [3, 2, 5, 1, 4, 11, 12, 13, 14];
/// Reminder lead minutes offered by the drawer selector (`0` = at prayer time).
pub const PRAYER_REMINDER_LEADS: [u8; 4] = [0, 5, 10, 15];
/// Keep Awake duration presets in minutes, in display order (`0` = indefinite).
pub const AWAKE_DURATION_PRESETS: [u32; 5] = [15, 30, 60, 180, 0];
/// Keep Awake default duration used for fresh settings and unknown imported values.
pub const AWAKE_DEFAULT_MINUTES: u32 = 60;

/// Normalizes a user-entered Shopify store domain (`https://shop.myshopify.com/` -> `shop.myshopify.com`).
/// Non-HTTPS schemes are preserved so [`is_valid_shopify_store_domain`] rejects them explicitly.
pub fn normalize_shopify_store_domain(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lowered = trimmed.to_ascii_lowercase();
    let without_scheme = if let Some(rest) = lowered.strip_prefix("https://") {
        rest
    } else if lowered.contains("://") {
        return lowered;
    } else {
        lowered.as_str()
    };
    without_scheme.trim_end_matches('/').to_owned()
}

/// Validates a Shopify store hostname: single subdomain `<shop>.myshopify.com` with no
/// scheme, port, path, credentials, or extra dot segments (HTTPS-only).
pub fn is_valid_shopify_store_domain(domain: &str) -> bool {
    let trimmed = domain.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return false;
    }
    if !trimmed.is_ascii()
        || trimmed.contains("://")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('@')
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some(shop) = lower.strip_suffix(".myshopify.com") else {
        return false;
    };
    if shop.is_empty() || shop.len() > 63 {
        return false;
    }
    let bytes = shop.as_bytes();
    bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

/// Maximum monitored Site Uptime endpoints (`SiteUptimeWidget.MaxEndpoints`).
pub const UPTIME_MAX_URLS: usize = 8;

/// `true` for a valid `http://` or `https://` uptime endpoint: non-empty dotted
/// host, optional explicit port, no userinfo credentials, no whitespace.
pub fn is_valid_uptime_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return false;
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or_default();
    if rest.is_empty() {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().is_ok()),
        None => (authority, true),
    };
    port && !host.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !trimmed.chars().any(char::is_whitespace)
}

impl DockSettings {
    /// Trims, validates, de-duplicates (case-insensitively) and caps the monitored
    /// uptime URL list, mirroring the reference behaviour where an invalid import
    /// value never rejects the whole settings file.
    pub fn normalize_uptime_urls(&mut self) {
        let mut urls: Vec<String> = Vec::with_capacity(self.uptime_urls.len().min(UPTIME_MAX_URLS));
        for url in &self.uptime_urls {
            let trimmed = url.trim();
            if is_valid_uptime_url(trimmed)
                && !urls.iter().any(|kept| kept.eq_ignore_ascii_case(trimmed))
            {
                urls.push(trimmed.to_owned());
            }
            if urls.len() == UPTIME_MAX_URLS {
                break;
            }
        }
        self.uptime_urls = urls;
    }

    /// Normalizes an imported Shopify store domain (scheme/trailing slash/case)
    /// so a pasted `https://shop.myshopify.com/` value loads instead of
    /// rejecting the whole settings file, mirroring the prayer/uptime fields.
    pub fn normalize_shopify_domain(&mut self) {
        let normalized = normalize_shopify_store_domain(&self.shopify_store_domain);
        self.shopify_store_domain = normalized;
    }

    /// Normalizes imported prayer fields: upper-cased two-letter ISO country, trimmed
    /// city, unknown calculation method reset to auto, unknown lead reset to zero.
    /// Matches the reference behaviour where an invalid import value never rejects the
    /// whole settings file.
    pub fn normalize_prayer_fields(&mut self) {
        let country = self.prayer_country.trim();
        self.prayer_country =
            if country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()) {
                country.to_ascii_uppercase()
            } else {
                String::new()
            };
        self.supabase_project_ref = self.supabase_project_ref.trim().to_ascii_lowercase();
        self.supabase_project_ref
            .truncate(self.supabase_project_ref.floor_char_boundary(20));
        self.leetcode_username = self.leetcode_username.trim().to_owned();
        self.leetcode_username
            .truncate(self.leetcode_username.floor_char_boundary(64));
        self.calendar_ics_path = self.calendar_ics_path.trim().trim_matches('"').to_owned();
        self.calendar_ics_path
            .truncate(self.calendar_ics_path.floor_char_boundary(512));
        self.prayer_city = self.prayer_city.trim().chars().take(80).collect();
        if self
            .prayer_method
            .is_some_and(|m| !PRAYER_METHOD_IDS.contains(&m))
        {
            self.prayer_method = None;
        }
        if !PRAYER_REMINDER_LEADS.contains(&self.prayer_reminder_lead_minutes) {
            self.prayer_reminder_lead_minutes = 0;
        }
        let mut seen_wc = std::collections::HashSet::new();
        self.worldclock_cities = self
            .worldclock_cities
            .iter()
            .filter_map(|raw| {
                let id = raw.trim().to_ascii_lowercase();
                let valid = !id.is_empty()
                    && id.len() <= 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                (valid && seen_wc.insert(id.clone())).then_some(id)
            })
            .take(32)
            .collect();
        self.normalize_awake_fields();
    }

    /// Resets an unknown imported Keep Awake duration to the default preset instead of
    /// rejecting the whole settings file.
    pub fn normalize_awake_fields(&mut self) {
        if !AWAKE_DURATION_PRESETS.contains(&self.awake_default_minutes) {
            self.awake_default_minutes = AWAKE_DEFAULT_MINUTES;
        }
    }

    /// Normalizes `markets_primary_symbol` to one of the five supported canonical tickers.
    pub fn normalize_markets_fields(&mut self) {
        let compact: String = self
            .markets_primary_symbol
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        self.markets_primary_symbol = if MARKETS_PRIMARY_SYMBOLS.contains(&compact.as_str()) {
            compact
        } else {
            default_markets_primary_symbol()
        };
    }

    /// The validated Aladhan calculation method, or `None` while auto is selected.
    pub fn prayer_method_id(&self) -> Option<u8> {
        self.prayer_method.filter(|m| PRAYER_METHOD_IDS.contains(m))
    }

    /// The configured prayer location, or `None` while country or city is unset.
    pub fn prayer_location(&self) -> Option<(&str, &str)> {
        let country = self.prayer_country.trim();
        let city = self.prayer_city.trim();
        (!country.is_empty() && !city.is_empty()).then_some((country, city))
    }

    /// Normalizes a Plausible site domain (`site_id`, e.g. `https://Example.COM/` -> `example.com`).
    pub fn normalize_plausible_site_id(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let without_scheme = trimmed
            .strip_prefix("https://")
            .or_else(|| trimmed.strip_prefix("http://"))
            .or_else(|| {
                let lower = trimmed.to_ascii_lowercase();
                if lower.starts_with("https://") {
                    Some(&trimmed[8..])
                } else if lower.starts_with("http://") {
                    Some(&trimmed[7..])
                } else {
                    None
                }
            })
            .unwrap_or(trimmed);
        let host = without_scheme
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches('.');
        if host.is_empty()
            || host.chars().any(|c| c.is_control() || c.is_whitespace())
            || host.len() > 128
        {
            return String::new();
        }
        host.to_ascii_lowercase()
    }

    /// Normalizes analytics widget non-secret settings on import/load.
    pub fn normalize_analytics_fields(&mut self) {
        self.plausible_site_id = Self::normalize_plausible_site_id(&self.plausible_site_id);
    }

    /// Canonicalizes app groups at the settings load/save boundary: member paths are
    /// trimmed, blank members dropped and case-insensitive duplicates collapsed to their
    /// first occurrence — across groups too, so a path claimed by an earlier group is
    /// stripped from later ones (first group wins; an app cannot render in two stacks,
    /// and left-over cross-group duplicates previously made every settings save fail
    /// validation with `AppGroupsInvalid`). Groups left with no members are dropped.
    /// Single-member groups are kept (created from the context menu before a second
    /// member is added; collapse already declines to render them). A group whose id is
    /// blank receives a freshly generated unique id; an existing id is never rewritten
    /// because layout tokens (`group:<id>`) persisted in `dock_item_order` refer to it.
    pub fn normalize_app_groups(&mut self) {
        let mut used_ids: BTreeSet<String> = self
            .app_groups
            .iter()
            .filter(|group| !group.id.trim().is_empty())
            .map(|group| ordinal_ignore_case_key(&group.id))
            .collect();
        let mut seen_global = BTreeSet::new();
        let mut groups: Vec<DockAppGroup> = Vec::with_capacity(self.app_groups.len());
        for group in std::mem::take(&mut self.app_groups) {
            let mut paths: Vec<String> = Vec::with_capacity(group.executable_paths.len());
            for raw in &group.executable_paths {
                let trimmed = raw.trim();
                if !trimmed.is_empty() && seen_global.insert(ordinal_ignore_case_key(trimmed)) {
                    paths.push(trimmed.to_owned());
                }
            }
            if paths.is_empty() {
                continue;
            }
            let mut group = DockAppGroup {
                executable_paths: paths,
                ..group
            };
            if group.id.trim().is_empty() {
                group.id = generated_app_group_id(&used_ids);
            }
            used_ids.insert(ordinal_ignore_case_key(&group.id));
            groups.push(group);
        }
        self.app_groups = groups;
    }

    pub(crate) fn extra_str(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(Value::as_str)
    }

    pub(crate) fn stats_meter_bits(&self) -> u64 {
        match self.extra.get("StatsMeters") {
            Some(Value::Number(number)) => number.as_u64().unwrap_or(0),
            Some(Value::String(text)) => text.split(',').fold(0u64, |bits, token| {
                bits | match token.trim() {
                    "Cpu" => stats_meters::CPU,
                    "Memory" => stats_meters::MEMORY,
                    "Gpu" => stats_meters::GPU,
                    "GpuTemperature" => stats_meters::GPU_TEMPERATURE,
                    _ => 0,
                }
            }),
            None => u64::from(self.stats_meters),
            _ => 0,
        }
    }

    /// Returns one stable code per violated reference validation rule; empty means valid.
    pub fn validate(&self) -> Vec<&'static str> {
        let mut errors: Vec<&'static str> = Vec::new();
        let turkish = self.language.trim().to_ascii_lowercase().starts_with("tr");

        // Width / height / spacing & focus ranges (reference sliders).
        for (value, lo, hi, code) in [
            (
                self.dock_width_pixels,
                72,
                5000,
                "DockWidthPixelsOutOfRange",
            ),
            (
                self.dock_width_percent,
                10,
                100,
                "DockWidthPercentOutOfRange",
            ),
            (
                self.dock_height_pixels,
                20,
                400,
                "DockHeightPixelsOutOfRange",
            ),
            (
                self.dock_height_percent,
                2,
                25,
                "DockHeightPercentOutOfRange",
            ),
            (
                self.dock_top_gap_pixels,
                0,
                200,
                "DockTopGapPixelsOutOfRange",
            ),
            (
                self.dock_top_gap_percent,
                0,
                100,
                "DockTopGapPercentOutOfRange",
            ),
            (
                self.dock_bottom_gap_pixels,
                0,
                200,
                "DockBottomGapPixelsOutOfRange",
            ),
            (
                self.dock_bottom_gap_percent,
                0,
                100,
                "DockBottomGapPercentOutOfRange",
            ),
            (self.focus_minutes, 1, 90, "FocusMinutesOutOfRange"),
            (
                self.focus_break_minutes,
                1,
                30,
                "FocusBreakMinutesOutOfRange",
            ),
            (self.focus_sessions, 1, 8, "FocusSessionsOutOfRange"),
        ] {
            if !(lo..=hi).contains(&value) {
                errors.push(code);
            }
        }

        // Surface opacity/border rules.
        for (code, value) in [
            ("DockOpacityOutOfRange", self.dock_opacity),
            ("MenuOpacityOutOfRange", self.menu_opacity),
            ("WidgetOpacityOutOfRange", self.widget_opacity),
            ("SettingsOpacityOutOfRange", self.settings_opacity),
        ] {
            if !is_finite(value) || !(0.0..=1.0).contains(&value) {
                errors.push(code);
            }
        }
        for (thickness, color) in [
            (
                self.dock_border_thickness,
                self.dock_border_color.as_deref(),
            ),
            (
                self.menu_border_thickness,
                self.menu_border_color.as_deref(),
            ),
            (
                self.widget_border_thickness,
                self.widget_border_color.as_deref(),
            ),
            (
                self.settings_border_thickness,
                self.settings_border_color.as_deref(),
            ),
        ] {
            if !is_border_valid(thickness, color) {
                errors.push("BorderStyleInvalid");
                break;
            }
        }
        if !is_finite(self.dock_scale)
            || !(dock_metrics::MIN_DOCK_SCALE..=dock_metrics::MAX_DOCK_SCALE)
                .contains(&self.dock_scale)
        {
            errors.push("DockScaleOutOfRange");
        }
        if !is_finite(self.dock_icon_scale)
            || !(dock_metrics::MIN_ICON_SCALE..=dock_metrics::MAX_ICON_SCALE)
                .contains(&self.dock_icon_scale)
        {
            errors.push("DockIconScaleOutOfRange");
        }

        // Glass/island/font fields mirror the load-time clamps in
        // `try_load_from`. Without finite checks here a programmatic NaN
        // would serialize as `null` on save and poison the file for the
        // next load (which then rejects the whole settings document).
        for (code, value, range) in [
            (
                "DynamicIslandOpacityOutOfRange",
                self.dynamic_island_opacity,
                0.1..=1.0,
            ),
            (
                "GlassBlurSigmaOutOfRange",
                self.glass_blur_sigma,
                0.0..=36.0,
            ),
            (
                "GlassSaturationOutOfRange",
                self.glass_saturation,
                0.8..=2.0,
            ),
            ("GlassEdgeGlowOutOfRange", self.glass_edge_glow, 0.0..=1.0),
            (
                "IconContainerOpacityOutOfRange",
                self.icon_container_opacity,
                0.0..=1.0,
            ),
            ("GlassNoiseOutOfRange", self.glass_noise, 0.0..=1.0),
            (
                "GlassReadabilityOutOfRange",
                self.glass_readability,
                0.0..=1.0,
            ),
            (
                "UiFontSizeOutOfRange",
                f64::from(self.ui_font_size),
                9.0..=24.0,
            ),
        ] {
            if !is_finite(value) || !range.contains(&value) {
                errors.push(code);
            }
        }

        // Pin order.
        if let Some(order) = &self.pin_order
            && (contains_blank(order) || has_duplicates_ignore_case(order))
        {
            errors.push("PinOrderInvalid");
        }

        // Widget subset invariant: enabled Γèå installed, both from the reference supported catalog.
        if self
            .enabled_widgets
            .iter()
            .any(|id| !is_supported_widget_id(id))
            || self
                .installed_widgets
                .iter()
                .any(|id| !is_supported_widget_id(id))
        {
            errors.push("UnsupportedWidgetId");
        }
        if has_duplicates_ignore_case(&self.enabled_widgets)
            || has_duplicates_ignore_case(&self.installed_widgets)
        {
            errors.push("DuplicateWidgetId");
        }
        if self.enabled_widgets.iter().any(|id| {
            !self
                .installed_widgets
                .iter()
                .any(|installed| installed.eq_ignore_ascii_case(id))
        }) {
            errors.push("EnabledWidgetNotInstalled");
        }
        if contains_blank(&self.widget_order) || has_duplicates_ignore_case(&self.widget_order) {
            errors.push("WidgetOrderInvalid");
        }
        if contains_blank(&self.stack_folders) {
            errors.push("StackFoldersInvalid");
        }

        // Hotkeys: presets/custom strings and the launcher-vs-dock conflict.
        if !HotkeyBinding::is_valid_custom_string(self.custom_launcher_hotkey.as_deref()) {
            errors.push("CustomLauncherHotkeyInvalid");
        }
        if !HotkeyBinding::is_valid_custom_string(self.custom_dock_hotkey.as_deref()) {
            errors.push("CustomDockHotkeyInvalid");
        }
        let launcher =
            HotkeyBinding::resolve(self.launcher_hotkey, self.custom_launcher_hotkey.as_deref());
        let dock = HotkeyBinding::resolve(self.dock_hotkey, self.custom_dock_hotkey.as_deref());
        if HotkeyBinding::equals_binding(launcher.as_ref(), dock.as_ref()) {
            errors.push("HotkeysConflict");
        }
        if let Some(value) = self.extra_str("IslandToggleHotkey")
            && !value.trim().is_empty()
            && !HotkeyBinding::is_valid_custom_string(Some(value))
        {
            errors.push("IslandToggleHotkeyInvalid");
        }

        // Profiles: unique names (CurrentCultureIgnoreCase), valid widgets/ranges/hotkeys.
        let mut profile_names = BTreeSet::new();
        for profile in &self.profiles {
            if profile.name.trim().is_empty()
                || !profile_names.insert(culture_ignore_case_key(&profile.name, turkish))
            {
                errors.push("ProfileInvalid");
                break;
            }
            if profile
                .enabled_widgets
                .iter()
                .any(|id| !is_supported_widget_id(id))
                || profile
                    .installed_widgets
                    .iter()
                    .any(|id| !is_supported_widget_id(id))
            {
                errors.push("ProfileWidgetUnsupported");
                break;
            }
            if has_duplicates_ignore_case(&profile.enabled_widgets)
                || has_duplicates_ignore_case(&profile.installed_widgets)
                || contains_blank(&profile.widget_order)
                || has_duplicates_ignore_case(&profile.widget_order)
                || profile.enabled_widgets.iter().any(|id| {
                    !profile
                        .installed_widgets
                        .iter()
                        .any(|installed| installed.eq_ignore_ascii_case(id))
                })
            {
                errors.push("ProfileWidgetInvalid");
                break;
            }
            if profile
                .dock_width_pixels
                .is_some_and(|v| !(100..=5000).contains(&v))
                || profile
                    .dock_width_percent
                    .is_some_and(|v| !(10..=100).contains(&v))
            {
                errors.push("ProfileWidthOutOfRange");
                break;
            }
            if !HotkeyBinding::is_valid_custom_string(profile.custom_launcher_hotkey.as_deref())
                || !HotkeyBinding::is_valid_custom_string(profile.custom_dock_hotkey.as_deref())
            {
                errors.push("ProfileHotkeyInvalid");
                break;
            }
            let profile_launcher = HotkeyBinding::resolve(
                profile.launcher_hotkey.unwrap_or(HotkeyChoice::Disabled),
                profile.custom_launcher_hotkey.as_deref(),
            );
            let profile_dock = HotkeyBinding::resolve(
                profile.dock_hotkey.unwrap_or(HotkeyChoice::Disabled),
                profile.custom_dock_hotkey.as_deref(),
            );
            if HotkeyBinding::equals_binding(profile_launcher.as_ref(), profile_dock.as_ref()) {
                errors.push("ProfileHotkeyConflict");
                break;
            }
        }

        // Groups: unique ids (ordinal ignore case), names (culture ignore case) and paths.
        // Normalized settings never carry a blank member or a memberless group
        // (`normalize_app_groups` drops both); flagging them here keeps direct
        // `validate()` callers honest. A single member is valid.
        let mut group_ids = BTreeSet::new();
        let mut group_names = BTreeSet::new();
        let mut group_paths = BTreeSet::new();
        for group in &self.app_groups {
            if group.id.trim().is_empty()
                || group.name.trim().is_empty()
                || group.executable_paths.is_empty()
                || contains_blank(&group.executable_paths)
                || !group_ids.insert(ordinal_ignore_case_key(&group.id))
                || !group_names.insert(culture_ignore_case_key(&group.name, turkish))
                || group
                    .executable_paths
                    .iter()
                    .any(|path| !group_paths.insert(ordinal_ignore_case_key(path)))
            {
                errors.push("AppGroupsInvalid");
                break;
            }
        }

        // Flags, enum-like extras and misc lengths.
        if self.stats_meter_bits() & !stats_meters::ALL != 0 {
            errors.push("StatsMetersInvalid");
        }
        if self
            .dock_corner_radius
            .is_some_and(|radius| !(0..=48).contains(&radius))
        {
            errors.push("DockCornerRadiusOutOfRange");
        }
        // Shell style & curated preset fields (theme gallery slice T1).
        if !(0..=200).contains(&self.island_gap_dips) {
            errors.push("IslandGapDipsOutOfRange");
        }
        if !is_finite(self.icon_container_opacity)
            || !(0.0..=1.0).contains(&self.icon_container_opacity)
        {
            errors.push("IconContainerOpacityOutOfRange");
        }
        if !is_finite(self.glass_noise) || !(0.0..=1.0).contains(&self.glass_noise) {
            errors.push("GlassNoiseOutOfRange");
        }
        if !is_finite(self.glass_readability) || !(0.0..=1.0).contains(&self.glass_readability) {
            errors.push("GlassReadabilityOutOfRange");
        }
        if self.weather_city.len() > 80 {
            errors.push("WeatherCityTooLong");
        }
        // Prayer fields are normalized on import (`normalize_prayer_fields`), so an invalid
        // method/lead here means a hand-edited or corrupted file.
        if self
            .prayer_method
            .is_some_and(|m| !PRAYER_METHOD_IDS.contains(&m))
        {
            errors.push("PrayerMethodInvalid");
        }
        if !PRAYER_REMINDER_LEADS.contains(&self.prayer_reminder_lead_minutes) {
            errors.push("PrayerReminderLeadInvalid");
        }
        if !AWAKE_DURATION_PRESETS.contains(&self.awake_default_minutes) {
            errors.push("AwakeDefaultMinutesInvalid");
        }
        if self.prayer_city.len() > 80 || self.prayer_country.len() > 2 {
            errors.push("PrayerLocationTooLong");
        }
        if self.plausible_site_id.len() > 128
            || self
                .plausible_site_id
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            errors.push("PlausibleSiteIdInvalid");
        }
        if self.youtube_channel_id.len() > 128 {
            errors.push("YouTubeChannelIdTooLong");
        }
        if self.social_twitch_handle.len() > 128 {
            errors.push("SocialTwitchHandleTooLong");
        }
        if self.social_kick_handle.len() > 128 {
            errors.push("SocialKickHandleTooLong");
        }
        if self.social_instagram_handle.len() > 128 {
            errors.push("SocialInstagramHandleTooLong");
        }
        if self.social_x_handle.len() > 128 {
            errors.push("SocialXHandleTooLong");
        }
        if !is_finite(self.finance_monthly_goal_usd)
            || !(FINANCE_MONTHLY_GOAL_MIN_USD..=FINANCE_MONTHLY_GOAL_MAX_USD)
                .contains(&self.finance_monthly_goal_usd)
        {
            errors.push("FinanceMonthlyGoalOutOfRange");
        }
        if !self.shopify_store_domain.trim().is_empty()
            && !is_valid_shopify_store_domain(&self.shopify_store_domain)
        {
            errors.push("ShopifyStoreDomainInvalid");
        }
        if !(15..=300).contains(&self.wireless_battery_poll_seconds) {
            errors.push("WirelessPollOutOfRange");
        }
        if ![0, 10, 20, 30].contains(&self.wireless_battery_low_threshold) {
            errors.push("WirelessThresholdInvalid");
        }
        // reference DockSettingsStore.IsValid(): display-care values must stay inside the
        // exact slider/dropdown ranges, otherwise the whole file falls back to defaults.
        if !(5..=120).contains(&self.burn_in_shift_minutes) {
            errors.push("BurnInShiftMinutesOutOfRange");
        }
        if ![0, 10, 20, 30, 50].contains(&self.oled_low_battery_threshold) {
            errors.push("OledLowBatteryThresholdInvalid");
        }
        if ![0, 30, 60, 120].contains(&self.animation_fps_cap) {
            errors.push("AnimationFpsCapInvalid");
        }
        if self.ignored_wireless_devices.len() > 128
            || contains_blank(&self.ignored_wireless_devices)
            || self
                .ignored_wireless_devices
                .iter()
                .any(|id| id.len() > 256)
        {
            errors.push("IgnoredWirelessDevicesInvalid");
        }
        if self.wireless_device_aliases.len() > 128
            || self.wireless_device_aliases.iter().any(|(key, value)| {
                key.trim().is_empty()
                    || key.len() > 256
                    || value.trim().is_empty()
                    || value.len() > 120
            })
        {
            errors.push("WirelessDeviceAliasesInvalid");
        }
        let theme_pack = if self.theme_pack.trim().is_empty() {
            self.extra_str("ThemePack").unwrap_or("")
        } else {
            self.theme_pack.trim()
        };
        if !is_safe_theme_id(theme_pack) && !theme_pack.trim().is_empty() {
            errors.push("ThemePackInvalid");
        }
        let island_visibility = self
            .extra_str("DynamicIslandVisibility")
            .unwrap_or_else(|| island_visibility_name(self.dynamic_island_visibility));
        if !island_visibility.eq_ignore_ascii_case("Always")
            && !island_visibility.eq_ignore_ascii_case("DesktopOnly")
        {
            errors.push("IslandVisibilityInvalid");
        }
        let date_style = self
            .extra_str("DateStyle")
            .unwrap_or_else(|| clock_date_style_name(self.date_style));
        if ![
            "DayAndShortDate",
            "ShortDateOnly",
            "NumericDate",
            "MonthDayWeekday",
            "Hidden",
        ]
        .iter()
        .any(|valid| date_style.eq_ignore_ascii_case(valid))
        {
            errors.push("DateStyleInvalid");
        }
        let date_format = self
            .extra_str("DateFormat")
            .unwrap_or_else(|| clock_date_format_name(self.date_format));
        if ![
            "System",
            "DdMmYyyy",
            "DdMmYy",
            "MmDdYyyy",
            "YyyyMmDd",
            "DdMmYyyyDots",
        ]
        .iter()
        .any(|valid| date_format.eq_ignore_ascii_case(valid))
        {
            errors.push("DateFormatInvalid");
        }

        // Dynamic Island order/placement maps: keys/values must be supported widget IDs
        // (catalog widgets, hidden legacy aliases or `custom:<slug>`), unique under the reference
        // OrdinalIgnoreCase comparer — `"Clock"` and `"clock"` are the same placement. The caps
        // are safety limits, not the catalog card count.
        let typed_placements_invalid = self.dynamic_island_placements.len() > MAX_ISLAND_PLACEMENTS
            || has_duplicate_keys_ignore_case(self.dynamic_island_placements.keys())
            || self.dynamic_island_placements.iter().any(|(id, display)| {
                !is_supported_widget_id(id) || !valid_monitor_reference(display, 32)
            });
        let extra_placements_invalid = match self.extra.get("DynamicIslandPlacements") {
            Some(Value::Object(placements)) => {
                placements.len() > MAX_ISLAND_PLACEMENTS
                    || has_duplicate_keys_ignore_case(placements.keys())
                    || placements.iter().any(|(id, display)| {
                        !is_supported_widget_id(id)
                            || !display
                                .as_str()
                                .is_some_and(|value| valid_monitor_reference(value, 32))
                    })
            }
            _ => false,
        };
        if typed_placements_invalid || extra_placements_invalid {
            errors.push("IslandPlacementInvalid");
        }

        // Dragged island landing spots: bounded count, short keys, a device name
        // and finite offsets. Rejecting corrupt entries keeps a moved island from
        // being placed at an absurd coordinate after an edited settings.json.
        let extra_positions_invalid =
            match self.extra.get("DynamicIslandCustomPositions") {
                Some(Value::Object(positions)) => {
                    positions.len() > 16
                        || positions.iter().any(|(key, value)| {
                            !valid_monitor_reference(key, 64)
                                || !value.as_object().is_some_and(|item| {
                                    item.get("device")
                                        .and_then(Value::as_str)
                                        .is_some_and(|device| valid_monitor_reference(device, 64))
                                        && item.get("dx").and_then(Value::as_f64).is_some_and(
                                            |dx| dx.is_finite() && dx.abs() <= 100_000.0,
                                        )
                                        && item.get("dy").and_then(Value::as_f64).is_some_and(
                                            |dy| dy.is_finite() && dy.abs() <= 100_000.0,
                                        )
                                        && item.get("horizontalRatio").is_none_or(|ratio| {
                                            ratio.as_f64().is_some_and(|value| {
                                                value.is_finite() && (0.0..=1.0).contains(&value)
                                            })
                                        })
                                })
                        })
                }
                Some(_) => true,
                None => false,
            };
        if extra_positions_invalid {
            errors.push("IslandCustomPositionInvalid");
        }

        let extra_display_enabled_invalid = match self.extra.get("DynamicIslandDisplayEnabled") {
            Some(Value::Object(map)) => {
                map.len() > 16
                    || map.iter().any(|(key, value)| {
                        !valid_monitor_reference(key, 64) || !value.is_boolean()
                    })
            }
            Some(_) => true,
            None => false,
        };
        if extra_display_enabled_invalid {
            errors.push("IslandPlacementInvalid");
        }

        let typed_orders_invalid = self.dynamic_island_widget_orders.len()
            > MAX_ISLAND_MONITOR_ORDERS
            || self.dynamic_island_widget_orders.iter().any(|(key, ids)| {
                !valid_monitor_reference(key, 32)
                    || ids.len() > MAX_ISLAND_ORDER_IDS
                    || ids.iter().any(|id| !is_supported_widget_id(id))
                    || has_duplicates_ignore_case(ids)
            });
        let extra_orders_invalid = match self.extra.get("DynamicIslandWidgetOrders") {
            Some(Value::Object(orders)) => {
                orders.len() > MAX_ISLAND_MONITOR_ORDERS
                    || orders.iter().any(|(key, value)| {
                        !valid_monitor_reference(key, 32)
                            || !value.as_array().is_some_and(|ids| {
                                ids.len() <= MAX_ISLAND_ORDER_IDS
                                    && ids
                                        .iter()
                                        .all(|id| id.as_str().is_some_and(is_supported_widget_id))
                                    && !has_duplicates_ignore_case(
                                        &ids.iter()
                                            .filter_map(Value::as_str)
                                            .map(str::to_owned)
                                            .collect::<Vec<_>>(),
                                    )
                            })
                    })
            }
            _ => false,
        };
        if typed_orders_invalid || extra_orders_invalid {
            errors.push("IslandOrderInvalid");
        }
        if self.user_pinned_background_apps.len() > MAX_PINNED_TRAY_ICONS
            || contains_blank(&self.user_pinned_background_apps)
            || self
                .user_pinned_background_apps
                .iter()
                .any(|key| key.len() > MAX_PINNED_TRAY_KEY_LEN)
        {
            errors.push("PinnedTrayIconsInvalid");
        }

        errors
    }
}
