//! Opt-in dock personalization: chip layouts, hover expansion, conditional visibility,
//! per-widget glass and rotating widget groups.
//!
//! Everything lives in one settings key that is only written once the user changes
//! something, so an untouched settings file stays byte-for-byte what it was. Entries are
//! keyed by widget, not by chip: `worldclock@tokyo`, `currency:1` and `email:2` follow the
//! choice made for World Clock, Currency and Email.

use super::*;

use std::borrow::Cow;

use super::chip_looks::look_widget_id;

/// Most rotating groups kept in a settings file.
pub const MAX_WIDGET_GROUPS: usize = 8;
/// Most widgets in one rotating group.
pub const MAX_WIDGET_GROUP_MEMBERS: usize = 12;
/// Shortest automatic rotation. A faster one would be an animation, not a rotation.
pub const MIN_ROTATION_SECONDS: u32 = 5;
pub const MAX_ROTATION_SECONDS: u32 = 3600;
pub const DEFAULT_ROTATION_SECONDS: u32 = 15;
/// Default limit of the percentage rules.
pub const DEFAULT_RULE_PERCENT: u8 = 30;
/// Points a value must move past its limit before a visible chip hides again, so a reading
/// that sits on the limit does not make the dock jump.
pub const RULE_HYSTERESIS_POINTS: u8 = 3;
pub const DEFAULT_GLASS_OPACITY: u8 = 40;
const MINUTES_PER_DAY: u16 = 24 * 60;

/// One building block of a dock chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ChipPart {
    Icon,
    /// Name or second line, such as the city, the drive or the charging state.
    Text,
    /// Percentage or main value.
    Value,
    /// Level bar or recent trend.
    Graph,
}

impl ChipPart {
    pub const ALL: [Self; 4] = [Self::Icon, Self::Text, Self::Value, Self::Graph];

    /// Locale key of the part name.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Icon => "ChipPartIcon",
            Self::Text => "ChipPartText",
            Self::Value => "ChipPartValue",
            Self::Graph => "ChipPartGraph",
        }
    }
}

/// Order and visibility of the parts of a chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipPartLayout {
    order: [ChipPart; 4],
    hidden: [bool; 4],
}

impl Default for ChipPartLayout {
    /// Where the editor starts: every part, icon first.
    fn default() -> Self {
        Self {
            order: ChipPart::ALL,
            hidden: [false; 4],
        }
    }
}

impl ChipPartLayout {
    /// Builds a layout from a possibly incomplete order. Missing parts are appended hidden,
    /// so a file from a build with fewer parts keeps showing exactly what it showed.
    /// Returns `None` when no part would be visible.
    #[must_use]
    pub fn from_parts(order: &[ChipPart], hidden: &[ChipPart]) -> Option<Self> {
        let mut parts: Vec<(ChipPart, bool)> = Vec::with_capacity(4);
        for part in order {
            if !parts.iter().any(|(known, _)| known == part) {
                parts.push((*part, hidden.contains(part)));
            }
        }
        for part in ChipPart::ALL {
            if !parts.iter().any(|(known, _)| *known == part) {
                parts.push((part, true));
            }
        }
        let layout = Self {
            order: std::array::from_fn(|index| parts[index].0),
            hidden: std::array::from_fn(|index| parts[index].1),
        };
        let any_visible = layout.visible().next().is_some();
        any_visible.then_some(layout)
    }

    /// Every part in order, with whether it is shown.
    pub fn parts(&self) -> impl Iterator<Item = (ChipPart, bool)> + '_ {
        self.order
            .iter()
            .zip(&self.hidden)
            .map(|(part, hidden)| (*part, !hidden))
    }

    /// The shown parts, in order.
    pub fn visible(&self) -> impl Iterator<Item = ChipPart> + '_ {
        self.parts()
            .filter_map(|(part, visible)| visible.then_some(part))
    }

    #[must_use]
    pub fn is_visible(&self, part: ChipPart) -> bool {
        self.visible().any(|shown| shown == part)
    }

    /// Shows or hides a part. The last visible part stays: an empty chip could not be
    /// clicked, so it could not be repaired from the dock either.
    pub fn set_visible(&mut self, part: ChipPart, visible: bool) -> bool {
        let Some(index) = self.order.iter().position(|known| *known == part) else {
            return false;
        };
        if self.hidden[index] != visible {
            return false;
        }
        if !visible && self.visible().count() == 1 {
            return false;
        }
        self.hidden[index] = !visible;
        true
    }

    /// Moves a part one step towards the start or the end of the chip.
    pub fn move_part(&mut self, part: ChipPart, towards_end: bool) -> bool {
        let Some(index) = self.order.iter().position(|known| *known == part) else {
            return false;
        };
        let target = if towards_end {
            index + 1
        } else {
            index.wrapping_sub(1)
        };
        if target >= self.order.len() {
            return false;
        }
        self.order.swap(index, target);
        self.hidden.swap(index, target);
        true
    }
}

/// One group of Quick Settings buttons. A radio keeps its picker arrow beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QuickSettingsGroup {
    WiFi,
    Bluetooth,
    NightLight,
    /// Button that opens the full panel.
    Panel,
}

/// The Quick Settings groups from left to right.
pub type QuickSettingsOrder = [QuickSettingsGroup; 4];

impl QuickSettingsGroup {
    /// Every group, in the order of the original chip.
    pub const ALL: QuickSettingsOrder =
        [Self::WiFi, Self::Bluetooth, Self::NightLight, Self::Panel];

    /// Locale key of the group name.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::WiFi => "WiFi",
            Self::Bluetooth => "Bluetooth",
            Self::NightLight => "NightLight",
            Self::Panel => "QuickSettingsPanel",
        }
    }

    /// Completes a stored order: repeats are dropped and missing groups follow at the end,
    /// so no button can be lost.
    fn complete_order(stored: &[Self]) -> QuickSettingsOrder {
        let mut groups: Vec<Self> = Vec::with_capacity(4);
        for group in stored.iter().chain(&Self::ALL) {
            if !groups.contains(group) {
                groups.push(*group);
            }
        }
        std::array::from_fn(|index| groups[index])
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ChipPartLayoutJson {
    order: Vec<ChipPart>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hidden: Vec<ChipPart>,
}

impl Serialize for ChipPartLayout {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ChipPartLayoutJson {
            order: self.order.to_vec(),
            hidden: self
                .parts()
                .filter_map(|(part, visible)| (!visible).then_some(part))
                .collect(),
        }
        .serialize(serializer)
    }
}

/// What a visibility rule looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VisibilityTrigger {
    /// The widget's own percentage is below the limit.
    ValueBelow,
    /// The widget's own percentage is above the limit.
    ValueAbove,
    /// The battery of this PC is below the limit.
    BatteryBelow,
    /// This PC runs on battery power.
    OnBattery,
    /// This PC is plugged in.
    PluggedIn,
    /// The widget has something to show: a running timer, playing media, unread mail.
    Active,
    /// The local time is inside a daily window, which may cross midnight.
    TimeRange,
}

impl VisibilityTrigger {
    pub const ALL: [Self; 7] = [
        Self::ValueBelow,
        Self::ValueAbove,
        Self::BatteryBelow,
        Self::OnBattery,
        Self::PluggedIn,
        Self::Active,
        Self::TimeRange,
    ];

    /// Locale key of the option name.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::ValueBelow => "VisibilityRuleValueBelow",
            Self::ValueAbove => "VisibilityRuleValueAbove",
            Self::BatteryBelow => "VisibilityRuleBatteryBelow",
            Self::OnBattery => "VisibilityRuleOnBattery",
            Self::PluggedIn => "VisibilityRulePluggedIn",
            Self::Active => "VisibilityRuleActive",
            Self::TimeRange => "VisibilityRuleTimeRange",
        }
    }

    #[must_use]
    pub const fn uses_percent(self) -> bool {
        matches!(
            self,
            Self::ValueBelow | Self::ValueAbove | Self::BatteryBelow
        )
    }

    #[must_use]
    pub const fn uses_battery(self) -> bool {
        matches!(self, Self::BatteryBelow | Self::OnBattery | Self::PluggedIn)
    }

    /// Whether the rule reads the widget's own chip.
    #[must_use]
    pub const fn uses_chip(self) -> bool {
        matches!(self, Self::ValueBelow | Self::ValueAbove | Self::Active)
    }

    /// Whether a widget can report what the rule looks at. The settings page offers only
    /// these, so no rule can be chosen that would never do anything.
    #[must_use]
    pub fn applies_to(self, id: &str) -> bool {
        match self {
            Self::ValueBelow | Self::ValueAbove => reports_percentage(id),
            Self::Active => reports_activity(id),
            Self::BatteryBelow | Self::OnBattery | Self::PluggedIn | Self::TimeRange => true,
        }
    }
}

/// Shows a widget only while a condition holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct VisibilityRule {
    pub when: VisibilityTrigger,
    /// Limit of the percentage rules, `1..=99`.
    pub percent: u8,
    /// Minutes from midnight, local time.
    pub start_minute: u16,
    pub end_minute: u16,
}

/// Battery reading a rule may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleBattery {
    pub percent: u8,
    pub plugged_in: bool,
}

/// What the dock knows when it evaluates a rule. `None` means unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisibilityInputs {
    pub value_percent: Option<u8>,
    pub active: Option<bool>,
    pub battery: Option<RuleBattery>,
    pub minute_of_day: u16,
}

impl VisibilityRule {
    #[must_use]
    pub const fn new(when: VisibilityTrigger) -> Self {
        Self {
            when,
            percent: DEFAULT_RULE_PERCENT,
            start_minute: 9 * 60,
            end_minute: 18 * 60,
        }
    }

    /// Whether the widget is shown. An unknown reading shows the widget: a rule may only
    /// hide a chip on evidence, never because a value has not arrived yet.
    #[must_use]
    pub fn is_met(&self, inputs: &VisibilityInputs, was_visible: bool) -> bool {
        let slack = if was_visible {
            RULE_HYSTERESIS_POINTS
        } else {
            0
        };
        let below = |value: u8| value < self.percent.saturating_add(slack);
        match self.when {
            VisibilityTrigger::ValueBelow => inputs.value_percent.is_none_or(below),
            VisibilityTrigger::ValueAbove => inputs
                .value_percent
                .is_none_or(|value| value.saturating_add(slack) > self.percent),
            VisibilityTrigger::BatteryBelow => {
                inputs.battery.is_none_or(|battery| below(battery.percent))
            }
            VisibilityTrigger::OnBattery => {
                inputs.battery.is_none_or(|battery| !battery.plugged_in)
            }
            VisibilityTrigger::PluggedIn => inputs.battery.is_none_or(|battery| battery.plugged_in),
            VisibilityTrigger::Active => inputs.active.unwrap_or(true),
            VisibilityTrigger::TimeRange => {
                in_daily_window(inputs.minute_of_day, self.start_minute, self.end_minute)
            }
        }
    }

    fn normalized(mut self) -> Self {
        self.percent = self.percent.clamp(1, 99);
        self.start_minute = self.start_minute.min(MINUTES_PER_DAY - 1);
        self.end_minute = self.end_minute.min(MINUTES_PER_DAY - 1);
        self
    }
}

/// Whether `minute` is inside a daily window. Equal ends mean the whole day.
fn in_daily_window(minute: u16, start: u16, end: u16) -> bool {
    match start.cmp(&end) {
        std::cmp::Ordering::Equal => true,
        std::cmp::Ordering::Less => (start..end).contains(&minute),
        std::cmp::Ordering::Greater => minute >= start || minute < end,
    }
}

/// Fill drawn on a widget's own card, on top of the dock glass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetGlass {
    /// `#RRGGBB`.
    pub color: String,
    /// `0..=100`; `0` leaves only the dock glass.
    pub opacity: u8,
}

impl WidgetGlass {
    /// Accepts `#RRGGBB` in any case.
    #[must_use]
    pub fn new(color: &str, opacity: u8) -> Option<Self> {
        let digits = color.trim().strip_prefix('#')?;
        (digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| Self {
            color: format!("#{}", digits.to_ascii_uppercase()),
            opacity: opacity.min(100),
        })
    }

    #[must_use]
    pub fn rgb(&self) -> Option<(u8, u8, u8)> {
        let channel = |from: usize| u8::from_str_radix(self.color.get(from..from + 2)?, 16).ok();
        Some((channel(1)?, channel(3)?, channel(5)?))
    }
}

/// Everything a user changed about one widget's chip.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetPersonal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<ChipPartLayout>,
    /// Order of the Quick Settings buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buttons: Option<QuickSettingsOrder>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expand: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<VisibilityRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glass: Option<WidgetGlass>,
}

impl WidgetPersonal {
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Widgets that take turns in one place on the dock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetGroup {
    /// Widget keys. The first one gives the group its place on the dock.
    pub members: Vec<String>,
    /// Seconds each member is shown; `0` only changes by keyboard or mouse wheel.
    pub interval_seconds: u32,
}

impl Default for WidgetGroup {
    fn default() -> Self {
        Self {
            members: Vec::new(),
            interval_seconds: DEFAULT_ROTATION_SECONDS,
        }
    }
}

impl WidgetGroup {
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.member_index(id).is_some()
    }

    fn member_index(&self, id: &str) -> Option<usize> {
        let key = personal_widget_key(id);
        self.members.iter().position(|member| *member == key)
    }
}

/// The `WidgetPersonalization` settings key.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetPersonalization {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub widgets: BTreeMap<String, WidgetPersonal>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<WidgetGroup>,
    /// State before a ready-made profile was applied, until it is undone or kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_undo: Option<Box<WidgetPresetUndo>>,
}

impl WidgetPersonalization {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.widgets.is_empty() && self.groups.is_empty() && self.preset_undo.is_none()
    }

    /// Whether any widget may be hidden by a rule.
    #[must_use]
    pub fn has_rules(&self) -> bool {
        self.widgets.values().any(|widget| widget.rule.is_some())
    }

    /// Reads every entry on its own: one malformed value falls back to the plain chip
    /// instead of rejecting the whole settings document.
    fn from_value(value: Value) -> Self {
        let Value::Object(mut fields) = value else {
            return Self::default();
        };
        let mut result = Self::default();
        if let Some(Value::Object(widgets)) = fields.remove("Widgets") {
            for (id, value) in widgets {
                let personal = read_widget(value);
                if !personal.is_default() {
                    result.widgets.insert(id, personal);
                }
            }
        }
        if let Some(Value::Array(groups)) = fields.remove("Groups") {
            result.groups = groups.into_iter().filter_map(read_group).collect();
        }
        result.preset_undo = fields
            .remove("PresetUndo")
            .and_then(|value| serde_json::from_value(value).ok())
            .map(Box::new);
        result.normalize();
        result
    }

    /// Canonical keys, valid limits, one group per widget and no empty entry.
    pub(super) fn normalize(&mut self) {
        let widgets = std::mem::take(&mut self.widgets);
        for (id, mut personal) in widgets {
            let key = personal_widget_key(&id).into_owned();
            if !is_supported_widget_id(&key) {
                continue;
            }
            if !supports_chip_layout(&key) {
                personal.layout = None;
            }
            personal.buttons = personal
                .buttons
                .filter(|order| supports_button_order(&key) && *order != QuickSettingsGroup::ALL);
            personal.rule = personal
                .rule
                .filter(|rule| rule.when.applies_to(&key))
                .map(VisibilityRule::normalized);
            personal.glass = personal
                .glass
                .and_then(|glass| WidgetGlass::new(&glass.color, glass.opacity));
            if !personal.is_default() {
                self.widgets.entry(key).or_insert(personal);
            }
        }
        let mut taken = BTreeSet::new();
        for group in &mut self.groups {
            let members = std::mem::take(&mut group.members);
            group.members = members
                .iter()
                .map(|id| personal_widget_key(id).into_owned())
                .filter(|key| is_supported_widget_id(key) && taken.insert(key.clone()))
                .take(MAX_WIDGET_GROUP_MEMBERS)
                .collect();
            group.interval_seconds = normalized_interval(group.interval_seconds);
        }
        self.groups.retain(|group| !group.members.is_empty());
        self.groups.truncate(MAX_WIDGET_GROUPS);
    }
}

/// `0` stays manual; anything else is kept inside the supported range.
#[must_use]
pub fn normalized_interval(seconds: u32) -> u32 {
    if seconds == 0 {
        0
    } else {
        seconds.clamp(MIN_ROTATION_SECONDS, MAX_ROTATION_SECONDS)
    }
}

fn read_list<T: serde::de::DeserializeOwned>(value: Option<Value>) -> Vec<T> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect()
}

fn read_number<T: TryFrom<u64>>(value: Option<&Value>) -> Option<T> {
    value.and_then(Value::as_u64)?.try_into().ok()
}

fn read_widget(value: Value) -> WidgetPersonal {
    let Value::Object(mut fields) = value else {
        return WidgetPersonal::default();
    };
    let layout = match fields.remove("Layout") {
        Some(Value::Object(mut layout)) => {
            let order: Vec<ChipPart> = read_list(layout.remove("Order"));
            let hidden: Vec<ChipPart> = read_list(layout.remove("Hidden"));
            (!order.is_empty())
                .then(|| ChipPartLayout::from_parts(&order, &hidden))
                .flatten()
        }
        _ => None,
    };
    let buttons: Vec<QuickSettingsGroup> = read_list(fields.remove("Buttons"));
    WidgetPersonal {
        layout,
        buttons: (!buttons.is_empty()).then(|| QuickSettingsGroup::complete_order(&buttons)),
        expand: fields
            .get("Expand")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        rule: fields.get("Rule").and_then(read_rule),
        glass: fields.get("Glass").and_then(|glass| {
            WidgetGlass::new(
                glass.get("Color")?.as_str()?,
                read_number(glass.get("Opacity")).unwrap_or(DEFAULT_GLASS_OPACITY),
            )
        }),
    }
}

fn read_rule(value: &Value) -> Option<VisibilityRule> {
    let when = serde_json::from_value(value.get("When")?.clone()).ok()?;
    let defaults = VisibilityRule::new(when);
    Some(VisibilityRule {
        when,
        percent: read_number(value.get("Percent")).unwrap_or(defaults.percent),
        start_minute: read_number(value.get("StartMinute")).unwrap_or(defaults.start_minute),
        end_minute: read_number(value.get("EndMinute")).unwrap_or(defaults.end_minute),
    })
}

fn read_group(value: Value) -> Option<WidgetGroup> {
    let Value::Object(mut fields) = value else {
        return None;
    };
    Some(WidgetGroup {
        members: read_list(fields.remove("Members")),
        interval_seconds: read_number(fields.get("IntervalSeconds"))
            .unwrap_or(DEFAULT_ROTATION_SECONDS),
    })
}

impl<'de> Deserialize<'de> for WidgetPersonalization {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::from_value)
    }
}

/// Settings key of the widget a chip belongs to.
#[must_use]
pub fn personal_widget_key(id: &str) -> Cow<'_, str> {
    let key = look_widget_id(id);
    match custom_widget_slug(key) {
        Some(slug) if !key.starts_with("custom:") => Cow::Owned(format!("custom:{slug}")),
        _ => Cow::Borrowed(key),
    }
}

/// Whether the parts of a widget's chip can be rearranged. Quick Settings is six fixed
/// buttons without text, value or graph parts.
#[must_use]
pub fn supports_chip_layout(id: &str) -> bool {
    personal_widget_key(id).as_ref() != "QuickSettings"
}

/// Whether the buttons of a widget's chip can be reordered.
#[must_use]
pub fn supports_button_order(id: &str) -> bool {
    personal_widget_key(id).as_ref() == "QuickSettings"
}

/// Widgets whose chip reports a percentage a rule can compare.
#[must_use]
pub fn reports_percentage(id: &str) -> bool {
    let key = personal_widget_key(id);
    matches!(
        key.as_ref(),
        "SystemStats"
            | "Battery"
            | "BluetoothBattery"
            | "Audio"
            | "Brightness"
            | "DayProgress"
            | "WeekProgress"
            | "MonthProgress"
            | "YearProgress"
    ) || custom_widget_slug(&key).is_some()
        || ai_providers::WIDGETS
            .iter()
            .any(|(_, provider)| *provider == key)
}

/// Widgets that know whether they have something to show right now.
#[must_use]
pub fn reports_activity(id: &str) -> bool {
    matches!(
        personal_widget_key(id).as_ref(),
        "Media"
            | "Stopwatch"
            | "Countdown"
            | "Focus"
            | "Awake"
            | "Email"
            | "Todo"
            | "FileDrop"
            | "Twitch"
            | "Kick"
    )
}

impl DockSettings {
    /// What the user changed about the widget a chip belongs to.
    #[must_use]
    pub fn widget_personal(&self, id: &str) -> Option<&WidgetPersonal> {
        // Resolved for every chip on each dock pass; almost always there is nothing.
        if self.personalization.widgets.is_empty() {
            return None;
        }
        self.personalization
            .widgets
            .get(personal_widget_key(id).as_ref())
    }

    fn edit_widget_personal(&mut self, id: &str, edit: impl FnOnce(&mut WidgetPersonal)) {
        let key = personal_widget_key(id).into_owned();
        if !is_supported_widget_id(&key) {
            return;
        }
        let mut personal = self
            .personalization
            .widgets
            .remove(&key)
            .unwrap_or_default();
        edit(&mut personal);
        if !personal.is_default() {
            self.personalization.widgets.insert(key, personal);
        }
    }

    /// Stores the part layout of a widget; `None` returns to the original chip.
    pub fn set_chip_part_layout(&mut self, id: &str, layout: Option<ChipPartLayout>) {
        if layout.is_none() || supports_chip_layout(id) {
            self.edit_widget_personal(id, |personal| personal.layout = layout);
        }
    }

    /// The Quick Settings groups from left to right on the dock.
    #[must_use]
    pub fn quick_settings_order(&self) -> QuickSettingsOrder {
        self.widget_personal("QuickSettings")
            .and_then(|personal| personal.buttons)
            .unwrap_or(QuickSettingsGroup::ALL)
    }

    /// Stores the order of the Quick Settings groups; the original order stores nothing.
    pub fn set_quick_settings_order(&mut self, order: QuickSettingsOrder) {
        let buttons = Some(order).filter(|order| *order != QuickSettingsGroup::ALL);
        self.edit_widget_personal("QuickSettings", |personal| personal.buttons = buttons);
    }

    pub fn set_widget_expand(&mut self, id: &str, expand: bool) {
        self.edit_widget_personal(id, |personal| personal.expand = expand);
    }

    pub fn set_visibility_rule(&mut self, id: &str, rule: Option<VisibilityRule>) {
        if rule.is_none_or(|rule| rule.when.applies_to(id)) {
            let rule = rule.map(VisibilityRule::normalized);
            self.edit_widget_personal(id, |personal| personal.rule = rule);
        }
    }

    pub fn set_widget_glass(&mut self, id: &str, glass: Option<WidgetGlass>) {
        self.edit_widget_personal(id, |personal| personal.glass = glass);
    }

    /// Returns a widget to its plain chip. Its rotating group is a layout choice about
    /// several widgets, so it stays.
    pub fn clear_widget_personal(&mut self, id: &str) {
        self.personalization
            .widgets
            .remove(personal_widget_key(id).as_ref());
    }

    /// Index of the rotating group a widget belongs to.
    #[must_use]
    pub fn widget_group_index(&self, id: &str) -> Option<usize> {
        self.personalization
            .groups
            .iter()
            .position(|group| group.contains(id))
    }
}

/// One place on the dock after the rotating groups have been reduced to one chip each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RotationSlot {
    /// Index of the shown chip in the list that was passed in.
    pub chip: usize,
    /// Index of the chip whose place on the dock this is. It stays the same while the
    /// members of a group take turns, so moving the group moves one saved position.
    pub anchor: usize,
    /// Group the chip takes turns in, when it has at least two live chips.
    pub group: Option<usize>,
}

/// Keeps one chip per rotating group, at the place of the group's first live member.
///
/// `shown[group]` is the chip ID the dock shows for a group; a chip that is no longer live
/// falls back to the first member. A group with a single live chip behaves like no group.
#[must_use]
pub fn rotation_slots(
    chips: &[&str],
    groups: &[WidgetGroup],
    shown: &[Option<String>],
) -> Vec<RotationSlot> {
    let group_of: Vec<Option<usize>> = chips
        .iter()
        .map(|id| groups.iter().position(|group| group.contains(id)))
        .collect();
    let places: Vec<Option<RotationSlot>> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let live = || (0..chips.len()).filter(|chip| group_of[*chip] == Some(index));
            let anchor = group
                .members
                .iter()
                .find_map(|member| live().find(|chip| personal_widget_key(chips[*chip]) == *member))
                .or_else(|| live().next())?;
            let wanted = shown.get(index).and_then(Option::as_deref);
            Some(RotationSlot {
                chip: live()
                    .find(|chip| Some(chips[*chip]) == wanted)
                    .unwrap_or(anchor),
                anchor,
                group: (live().count() > 1).then_some(index),
            })
        })
        .collect();
    group_of
        .iter()
        .enumerate()
        .filter_map(|(chip, group)| match group {
            Some(group) => places[*group].filter(|slot| slot.anchor == chip),
            None => Some(RotationSlot {
                chip,
                anchor: chip,
                group: None,
            }),
        })
        .collect()
}

/// The next or previous live chip of a group, in the order of its member list; `None` when it
/// has only one.
#[must_use]
pub fn rotated_chip<'a>(
    chips: &[&'a str],
    group: &WidgetGroup,
    shown: Option<&str>,
    backwards: bool,
) -> Option<&'a str> {
    let mut live: Vec<(usize, &str)> = chips
        .iter()
        .filter_map(|id| Some((group.member_index(id)?, *id)))
        .collect();
    if live.len() < 2 {
        return None;
    }
    // Stable: several chips of one member keep their dock order.
    live.sort_by_key(|(member, _)| *member);
    let current = shown
        .and_then(|shown| live.iter().position(|(_, id)| *id == shown))
        .unwrap_or(0);
    let step = if backwards { live.len() - 1 } else { 1 };
    Some(live[(current + step) % live.len()].1)
}

#[cfg(test)]
#[path = "../../tests/unit/personalization_tests.rs"]
mod tests;
