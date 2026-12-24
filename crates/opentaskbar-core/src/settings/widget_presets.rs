//! Ready-made widget profiles: gaming, work, minimal, streaming and development.
//!
//! A profile only changes how widgets are presented: which ones are shown, their density,
//! chip layout, visibility rules and rotating groups. Accounts, credentials, tracked
//! repositories, symbols, cities, the theme and the dock itself are never touched, and a
//! widget that needs an account is never turned on by a profile.
//!
//! Both the state before and right after the profile was applied are kept until the user
//! undoes or keeps the change. Undoing reverts only what the profile changed and that still
//! matches what it applied, preserving any edits made afterwards; applying another profile
//! undoes the current one first so trying several in a row still starts from the user's own
//! state.

use super::*;

/// A ready-made set of widgets and chip styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetPreset {
    Gaming,
    Work,
    Minimal,
    Streamer,
    Developer,
}

impl WidgetPreset {
    pub const ALL: [Self; 5] = [
        Self::Gaming,
        Self::Work,
        Self::Minimal,
        Self::Streamer,
        Self::Developer,
    ];

    /// Locale keys of the profile name and description.
    #[must_use]
    pub const fn text_keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Gaming => ("WidgetPresetGaming", "WidgetPresetGamingDesc"),
            Self::Work => ("WidgetPresetWork", "WidgetPresetWorkDesc"),
            Self::Minimal => ("WidgetPresetMinimal", "WidgetPresetMinimalDesc"),
            Self::Streamer => ("WidgetPresetStreamer", "WidgetPresetStreamerDesc"),
            Self::Developer => ("WidgetPresetDeveloper", "WidgetPresetDeveloperDesc"),
        }
    }
}

/// Snapshot of the settings a widget profile may change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetPresetState {
    pub enabled_widgets: Vec<String>,
    pub installed_widgets: Vec<String>,
    pub show_clock_widget: bool,
    pub show_system_stats_widget: bool,
    pub global_widget_density: WidgetDensityMode,
    pub density_per_widget: bool,
    pub widget_density_overrides: BTreeMap<String, WidgetDensityMode>,
    #[serde(default, skip_serializing_if = "WidgetPersonalization::is_empty")]
    pub personalization: WidgetPersonalization,
}

impl WidgetPresetState {
    fn capture(settings: &DockSettings) -> Self {
        let mut personalization = settings.personalization.clone();
        personalization.preset_undo = None;
        Self {
            enabled_widgets: settings.enabled_widgets.clone(),
            installed_widgets: settings.installed_widgets.clone(),
            show_clock_widget: settings.show_clock_widget,
            show_system_stats_widget: settings.show_system_stats_widget,
            global_widget_density: settings.global_widget_density,
            density_per_widget: settings.widget_density_per_widget(),
            widget_density_overrides: settings.widget_density_overrides.clone(),
            personalization,
        }
    }

    fn apply_to(&self, settings: &mut DockSettings) {
        settings.enabled_widgets.clone_from(&self.enabled_widgets);
        settings
            .installed_widgets
            .clone_from(&self.installed_widgets);
        settings.show_clock_widget = self.show_clock_widget;
        settings.show_system_stats_widget = self.show_system_stats_widget;
        settings.global_widget_density = self.global_widget_density;
        settings
            .widget_density_overrides
            .clone_from(&self.widget_density_overrides);
        if settings.widget_density_per_widget() != self.density_per_widget {
            settings.set_widget_density_per_widget(self.density_per_widget);
        }
        settings.personalization.clone_from(&self.personalization);
        settings.personalization.preset_undo = None;
    }
}

/// Every setting a profile may change, before and right after the profile was applied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetPresetUndo {
    /// The profile that is applied now.
    pub preset: WidgetPreset,
    #[serde(flatten)]
    pub before: WidgetPresetState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<WidgetPresetState>,
}

/// What applying a profile would change. Lists hold widget keys such as `SystemStats`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WidgetPresetPreview {
    pub shown: Vec<String>,
    pub hidden: Vec<String>,
    /// Widgets that stay on but get another layout, rule, density or group.
    pub restyled: Vec<String>,
}

impl WidgetPresetPreview {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty() && self.hidden.is_empty() && self.restyled.is_empty()
    }
}

/// Widgets that show data of a signed-in account or a user-entered profile/repository.
#[must_use]
pub fn preset_needs_account(id: &str) -> bool {
    let key = personal_widget_key(id);
    matches!(
        key.as_ref(),
        "Email" | "GitStatus" | "GitHubActivity" | "Twitch" | "Kick" | "StockMarket"
    ) || key.starts_with("Dev")
        || key.starts_with("Social")
        || ai_providers::WIDGETS
            .iter()
            .any(|(_, provider)| *provider == key)
}

struct PresetPersonalSpec {
    widget: &'static str,
    only_if_enabled: bool,
    layout_order: Option<&'static [ChipPart]>,
    layout_hidden: &'static [ChipPart],
    expand: bool,
    rule: Option<VisibilityTrigger>,
    rule_percent: u8,
}

impl PresetPersonalSpec {
    const fn empty(widget: &'static str) -> Self {
        Self {
            widget,
            only_if_enabled: false,
            layout_order: None,
            layout_hidden: &[],
            expand: false,
            rule: None,
            rule_percent: DEFAULT_RULE_PERCENT,
        }
    }

    fn build(&self) -> WidgetPersonal {
        let layout = self
            .layout_order
            .and_then(|order| ChipPartLayout::from_parts(order, self.layout_hidden));
        let rule = self.rule.map(|when| {
            let mut rule = VisibilityRule::new(when);
            rule.percent = self.rule_percent;
            rule
        });
        WidgetPersonal {
            layout,
            buttons: None,
            expand: self.expand,
            rule,
            glass: None,
        }
    }
}

struct PresetGroupSpec {
    members: &'static [&'static str],
    interval_seconds: u32,
}

struct PresetSpec {
    density: WidgetDensityMode,
    enable: &'static [&'static str],
    keep: &'static [&'static str],
    keep_all_dev: bool,
    keep_all_ai: bool,
    personal: &'static [PresetPersonalSpec],
    groups: &'static [PresetGroupSpec],
}

impl PresetSpec {
    fn enables(&self, key: &str) -> bool {
        self.enable.iter().any(|id| id.eq_ignore_ascii_case(key))
    }

    fn keeps(&self, key: &str) -> bool {
        self.keep.iter().any(|id| id.eq_ignore_ascii_case(key))
            || (self.keep_all_dev && key.starts_with("Dev"))
            || (self.keep_all_ai
                && ai_providers::WIDGETS
                    .iter()
                    .any(|(_, provider)| *provider == key))
    }
}

const GAMING_STATS_ORDER: [ChipPart; 4] = [
    ChipPart::Icon,
    ChipPart::Value,
    ChipPart::Graph,
    ChipPart::Text,
];
const GAMING_STATS_HIDDEN: [ChipPart; 1] = [ChipPart::Text];

const GAMING_PERSONAL: [PresetPersonalSpec; 2] = [
    PresetPersonalSpec {
        layout_order: Some(&GAMING_STATS_ORDER),
        layout_hidden: &GAMING_STATS_HIDDEN,
        ..PresetPersonalSpec::empty("SystemStats")
    },
    PresetPersonalSpec {
        rule: Some(VisibilityTrigger::BatteryBelow),
        rule_percent: 30,
        ..PresetPersonalSpec::empty("Battery")
    },
];

const WORK_GROUPS: [PresetGroupSpec; 1] = [PresetGroupSpec {
    members: &["Todo", "QuickNotes"],
    interval_seconds: DEFAULT_ROTATION_SECONDS,
}];

const MINIMAL_PERSONAL: [PresetPersonalSpec; 1] = [PresetPersonalSpec {
    rule: Some(VisibilityTrigger::BatteryBelow),
    rule_percent: 30,
    ..PresetPersonalSpec::empty("Battery")
}];

const STREAMER_PERSONAL: [PresetPersonalSpec; 2] = [
    PresetPersonalSpec {
        only_if_enabled: true,
        rule: Some(VisibilityTrigger::Active),
        ..PresetPersonalSpec::empty("Twitch")
    },
    PresetPersonalSpec {
        only_if_enabled: true,
        rule: Some(VisibilityTrigger::Active),
        ..PresetPersonalSpec::empty("Kick")
    },
];

const STREAMER_GROUPS: [PresetGroupSpec; 1] = [PresetGroupSpec {
    members: &["SystemStats", "NetSpeed"],
    interval_seconds: DEFAULT_ROTATION_SECONDS,
}];

const DEVELOPER_PERSONAL: [PresetPersonalSpec; 1] = [PresetPersonalSpec {
    expand: true,
    ..PresetPersonalSpec::empty("SystemStats")
}];

const PRESET_SPECS: [PresetSpec; 5] = [
    PresetSpec {
        density: WidgetDensityMode::Compact,
        enable: &[
            "Clock",
            "SystemStats",
            "NetSpeed",
            "Audio",
            "Media",
            "BluetoothBattery",
            "Battery",
        ],
        keep: &[],
        keep_all_dev: false,
        keep_all_ai: false,
        personal: &GAMING_PERSONAL,
        groups: &[],
    },
    PresetSpec {
        density: WidgetDensityMode::Auto,
        enable: &["Clock", "Weather", "Todo", "QuickNotes", "Focus", "Battery"],
        keep: &["Email"],
        keep_all_dev: false,
        keep_all_ai: false,
        personal: &[],
        groups: &WORK_GROUPS,
    },
    PresetSpec {
        density: WidgetDensityMode::Compact,
        enable: &["Clock", "Battery"],
        keep: &[],
        keep_all_dev: false,
        keep_all_ai: false,
        personal: &MINIMAL_PERSONAL,
        groups: &[],
    },
    PresetSpec {
        density: WidgetDensityMode::Auto,
        enable: &["Clock", "Audio", "SystemStats", "NetSpeed", "Media"],
        keep: &[
            "Twitch",
            "Kick",
            "SocialTwitch",
            "SocialKick",
            "SocialYouTube",
        ],
        keep_all_dev: false,
        keep_all_ai: false,
        personal: &STREAMER_PERSONAL,
        groups: &STREAMER_GROUPS,
    },
    PresetSpec {
        density: WidgetDensityMode::Auto,
        enable: &["Clock", "SystemStats", "NetSpeed"],
        keep: &["GitStatus", "GitHubActivity", "ClipboardHistory"],
        keep_all_dev: true,
        keep_all_ai: true,
        personal: &DEVELOPER_PERSONAL,
        groups: &[],
    },
];

fn preset_spec(preset: WidgetPreset) -> &'static PresetSpec {
    let index = match preset {
        WidgetPreset::Gaming => 0,
        WidgetPreset::Work => 1,
        WidgetPreset::Minimal => 2,
        WidgetPreset::Streamer => 3,
        WidgetPreset::Developer => 4,
    };
    &PRESET_SPECS[index]
}

/// Checks whether a widget is enabled in the persisted lists/flags regardless of `focus_mode`.
fn is_widget_configured_enabled(settings: &DockSettings, id: &str) -> bool {
    let id = widget_comparison_id(id);
    if id.eq_ignore_ascii_case("Clock") && settings.show_clock_widget {
        return true;
    }
    if id.eq_ignore_ascii_case("SystemStats") && settings.show_system_stats_widget {
        return true;
    }
    settings
        .enabled_widgets
        .iter()
        .any(|widget| widget_comparison_id(widget).eq_ignore_ascii_case(id))
}

fn configured_enabled_keys(settings: &DockSettings) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |id: &str| {
        let key = personal_widget_key(id).into_owned();
        if seen.insert(key.clone()) {
            keys.push(key);
        }
    };
    if settings.show_clock_widget {
        push("Clock");
    }
    if settings.show_system_stats_widget {
        push("SystemStats");
    }
    for widget in &settings.enabled_widgets {
        push(widget);
    }
    keys
}

fn widget_group_for<'a>(settings: &'a DockSettings, id: &str) -> Option<&'a WidgetGroup> {
    settings
        .personalization
        .groups
        .iter()
        .find(|group| group.contains(id))
}

fn apply_preset_spec(settings: &mut DockSettings, preset: WidgetPreset) {
    let spec = preset_spec(preset);

    for key in configured_enabled_keys(settings) {
        if custom_widget_slug(&key).is_some()
            || (spec.enables(&key) && !preset_needs_account(&key))
            || spec.keeps(&key)
        {
            continue;
        }
        settings.set_widget_enabled(&key, false);
    }

    for &id in spec.enable {
        if !preset_needs_account(id) {
            settings.set_widget_enabled(id, true);
        }
    }

    settings.global_widget_density = spec.density;
    if settings.widget_density_per_widget() {
        settings.set_widget_density_per_widget(false);
    }

    for style in spec.personal {
        if style.only_if_enabled && !is_widget_configured_enabled(settings, style.widget) {
            continue;
        }
        let mut personal = style.build();
        // Glass is a color choice of the user, not part of a profile.
        personal.glass = settings
            .widget_personal(style.widget)
            .and_then(|current| current.glass.clone());
        if personal.is_default() {
            settings.personalization.widgets.remove(style.widget);
        } else {
            settings
                .personalization
                .widgets
                .insert(style.widget.to_owned(), personal);
        }
    }

    if !spec.groups.is_empty() {
        let claimed: BTreeSet<&str> = spec
            .groups
            .iter()
            .flat_map(|group| group.members.iter().copied())
            .collect();
        settings.personalization.groups.retain(|group| {
            !group
                .members
                .iter()
                .any(|member| claimed.contains(&*personal_widget_key(member)))
        });
        let keep_limit = MAX_WIDGET_GROUPS.saturating_sub(spec.groups.len());
        settings.personalization.groups.truncate(keep_limit);
        for group in spec.groups {
            settings.personalization.groups.push(WidgetGroup {
                members: group
                    .members
                    .iter()
                    .map(|member| (*member).to_owned())
                    .collect(),
                interval_seconds: group.interval_seconds,
            });
        }
    }

    settings.personalization.normalize();
}

fn revert<T: PartialEq + Clone>(before: &T, applied: &T, current: &T) -> T {
    if applied != before && current == applied {
        before.clone()
    } else {
        current.clone()
    }
}

fn same_widget_id(left: &str, right: &str) -> bool {
    canonical_widget_setting_id(left).eq_ignore_ascii_case(&canonical_widget_setting_id(right))
}

fn anchored_insert_pos<T>(
    before: &[T],
    before_index: usize,
    result: &[T],
    same: &impl Fn(&T, &T) -> bool,
) -> usize {
    if let Some(pos) = before[..before_index]
        .iter()
        .rev()
        .find_map(|pred| result.iter().position(|item| same(item, pred)))
    {
        return pos + 1;
    }
    if let Some(pos) = before[before_index + 1..]
        .iter()
        .find_map(|succ| result.iter().position(|item| same(item, succ)))
    {
        return pos;
    }
    result.len()
}

fn merge_anchored_list<T: Clone>(
    before: &[T],
    applied: &[T],
    current: &[T],
    same: impl Fn(&T, &T) -> bool,
    mut prepare_returning: impl FnMut(&T, &[T]) -> Option<T>,
) -> Vec<T> {
    if current.len() == applied.len() && current.iter().zip(applied).all(|(c, a)| same(c, a)) {
        return before.to_vec();
    }

    let contains = |list: &[T], needle: &T| list.iter().any(|item| same(item, needle));
    let mut result: Vec<T> = current
        .iter()
        .filter(|item| contains(before, item) || !contains(applied, item))
        .cloned()
        .collect();

    for (index, item) in before.iter().enumerate() {
        if contains(applied, item) || contains(current, item) || contains(&result, item) {
            continue;
        }
        let Some(returning) = prepare_returning(item, &result) else {
            continue;
        };
        let pos = anchored_insert_pos(before, index, &result, &same);
        result.insert(pos, returning);
    }

    result
}

fn merge_density_overrides(
    before: &BTreeMap<String, WidgetDensityMode>,
    applied: &BTreeMap<String, WidgetDensityMode>,
    current: &BTreeMap<String, WidgetDensityMode>,
) -> BTreeMap<String, WidgetDensityMode> {
    let mut keys = BTreeSet::new();
    keys.extend(before.keys().map(String::as_str));
    keys.extend(applied.keys().map(String::as_str));
    keys.extend(current.keys().map(String::as_str));

    let mut merged = BTreeMap::new();
    for key in keys {
        if let Some(mode) = revert(
            &before.get(key).copied(),
            &applied.get(key).copied(),
            &current.get(key).copied(),
        ) {
            merged.insert(key.to_owned(), mode);
        }
    }
    merged
}

fn merge_widget_personal_map(
    before: &BTreeMap<String, WidgetPersonal>,
    applied: &BTreeMap<String, WidgetPersonal>,
    current: &BTreeMap<String, WidgetPersonal>,
) -> BTreeMap<String, WidgetPersonal> {
    let mut keys = BTreeSet::new();
    keys.extend(before.keys().map(String::as_str));
    keys.extend(applied.keys().map(String::as_str));
    keys.extend(current.keys().map(String::as_str));

    let default = WidgetPersonal::default();
    let mut merged = BTreeMap::new();
    for key in keys {
        let b = before.get(key).unwrap_or(&default);
        let a = applied.get(key).unwrap_or(&default);
        let c = current.get(key).unwrap_or(&default);
        let personal = WidgetPersonal {
            layout: revert(&b.layout, &a.layout, &c.layout),
            buttons: revert(&b.buttons, &a.buttons, &c.buttons),
            expand: revert(&b.expand, &a.expand, &c.expand),
            rule: revert(&b.rule, &a.rule, &c.rule),
            glass: revert(&b.glass, &a.glass, &c.glass),
        };
        if !personal.is_default() {
            merged.insert(key.to_owned(), personal);
        }
    }
    merged
}

fn merge_groups(
    before: &[WidgetGroup],
    applied: &[WidgetGroup],
    current: &[WidgetGroup],
) -> Vec<WidgetGroup> {
    merge_anchored_list(before, applied, current, PartialEq::eq, |group, merged| {
        if merged.len() >= MAX_WIDGET_GROUPS {
            return None;
        }
        let free_members: Vec<String> = group
            .members
            .iter()
            .filter(|member| !merged.iter().any(|existing| existing.contains(member)))
            .cloned()
            .collect();
        let keep = if group.members.len() < 2 {
            !free_members.is_empty() && free_members.len() == group.members.len()
        } else {
            free_members.len() >= 2
        };
        keep.then_some(WidgetGroup {
            members: free_members,
            interval_seconds: group.interval_seconds,
        })
    })
}

impl DockSettings {
    /// Returns the widget-level changes applying `preset` would make without mutating `self`.
    #[must_use]
    pub fn preview_widget_preset(&self, preset: WidgetPreset) -> WidgetPresetPreview {
        let mut after = self.clone();
        if after.personalization.preset_undo.is_some() {
            after.undo_widget_preset();
        }
        apply_preset_spec(&mut after, preset);

        let mut custom_keys = BTreeSet::new();
        for widget in self
            .enabled_widgets
            .iter()
            .chain(after.enabled_widgets.iter())
        {
            let key = personal_widget_key(widget).into_owned();
            if custom_widget_slug(&key).is_some() {
                custom_keys.insert(key);
            }
        }

        let mut preview = WidgetPresetPreview::default();
        let mut inspect = |id: &str| {
            let was_on = is_widget_configured_enabled(self, id);
            let now_on = is_widget_configured_enabled(&after, id);
            match (was_on, now_on) {
                (false, true) => preview.shown.push(id.to_owned()),
                (true, false) => preview.hidden.push(id.to_owned()),
                (true, true) => {
                    let density_changed =
                        resolve_widget_density(self, id) != resolve_widget_density(&after, id);
                    let personal_changed = self.widget_personal(id) != after.widget_personal(id);
                    let group_changed = widget_group_for(self, id) != widget_group_for(&after, id);
                    if density_changed || personal_changed || group_changed {
                        preview.restyled.push(id.to_owned());
                    }
                }
                (false, false) => {}
            }
        };

        for &id in &SUPPORTED_WIDGET_IDS {
            inspect(id);
        }
        for id in &custom_keys {
            inspect(id);
        }

        preview
    }

    /// Applies `preset` while keeping the pre-profile state for [`Self::undo_widget_preset`].
    pub fn apply_widget_preset(&mut self, preset: WidgetPreset) {
        if self.personalization.preset_undo.is_some() {
            self.undo_widget_preset();
        }
        let before = WidgetPresetState::capture(self);
        apply_preset_spec(self, preset);
        let applied = WidgetPresetState::capture(self);
        self.personalization.preset_undo = Some(Box::new(WidgetPresetUndo {
            preset,
            before,
            applied: Some(applied),
        }));
    }

    /// Reverts the parts the applied profile changed that still match what it applied,
    /// keeping any edits made afterwards.
    pub fn undo_widget_preset(&mut self) -> bool {
        let Some(undo) = self.personalization.preset_undo.take() else {
            return false;
        };
        let current = WidgetPresetState::capture(self);
        let before = undo.before;
        let applied = undo.applied.unwrap_or_else(|| {
            let mut simulated = self.clone();
            before.apply_to(&mut simulated);
            apply_preset_spec(&mut simulated, undo.preset);
            WidgetPresetState::capture(&simulated)
        });

        let mut enabled_widgets = merge_anchored_list(
            &before.enabled_widgets,
            &applied.enabled_widgets,
            &current.enabled_widgets,
            |left, right| same_widget_id(left, right),
            |item, _| Some(item.clone()),
        );
        let mut installed_widgets = merge_anchored_list(
            &before.installed_widgets,
            &applied.installed_widgets,
            &current.installed_widgets,
            |left, right| same_widget_id(left, right),
            |item, _| Some(item.clone()),
        );
        // A widget the user removed after the profile was applied stays removed.
        let listed = |list: &[String], id: &str| list.iter().any(|item| same_widget_id(item, id));
        enabled_widgets.retain(|id| {
            listed(&current.enabled_widgets, id)
                || listed(&current.installed_widgets, id)
                || !listed(&applied.installed_widgets, id)
        });
        for enabled in &enabled_widgets {
            if !installed_widgets
                .iter()
                .any(|installed| same_widget_id(installed, enabled))
            {
                installed_widgets.push(enabled.clone());
            }
        }

        let show_clock_widget = revert(
            &before.show_clock_widget,
            &applied.show_clock_widget,
            &current.show_clock_widget,
        );
        let show_system_stats_widget = revert(
            &before.show_system_stats_widget,
            &applied.show_system_stats_widget,
            &current.show_system_stats_widget,
        );
        let global_widget_density = revert(
            &before.global_widget_density,
            &applied.global_widget_density,
            &current.global_widget_density,
        );
        let density_per_widget = revert(
            &before.density_per_widget,
            &applied.density_per_widget,
            &current.density_per_widget,
        );
        let widget_density_overrides = merge_density_overrides(
            &before.widget_density_overrides,
            &applied.widget_density_overrides,
            &current.widget_density_overrides,
        );
        let mut personalization = WidgetPersonalization {
            widgets: merge_widget_personal_map(
                &before.personalization.widgets,
                &applied.personalization.widgets,
                &current.personalization.widgets,
            ),
            groups: merge_groups(
                &before.personalization.groups,
                &applied.personalization.groups,
                &current.personalization.groups,
            ),
            preset_undo: None,
        };
        personalization.normalize();

        self.enabled_widgets = enabled_widgets;
        self.installed_widgets = installed_widgets;
        self.show_clock_widget = show_clock_widget;
        self.show_system_stats_widget = show_system_stats_widget;
        self.global_widget_density = global_widget_density;
        self.widget_density_overrides = widget_density_overrides;
        if self.widget_density_per_widget() != density_per_widget {
            self.set_widget_density_per_widget(density_per_widget);
        }
        self.personalization = personalization;
        true
    }

    /// Discards the undo snapshot so the currently applied profile becomes permanent.
    pub fn keep_widget_preset(&mut self) {
        self.personalization.preset_undo = None;
    }

    /// Returns the currently applied profile while an undo snapshot is still active.
    #[must_use]
    pub fn applied_widget_preset(&self) -> Option<WidgetPreset> {
        self.personalization
            .preset_undo
            .as_ref()
            .map(|undo| undo.preset)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/widget_presets_tests.rs"]
mod tests;
