//! Power Mode widget controller, flyout spec builder, and event dispatcher.
//!
//! Completely notification-driven (zero polling). Reads and writes per-source
//! power mode overlays (separate battery and plugged-in modes) and system power
//! plans through [`PowerModeBackend`], with cached formatted strings for zero
//! hot-path allocations.

use crate::local_store::{self, JsonDocument};
use opentaskbar_ui::flyout::POWER_PIN_BIT;
use std::collections::HashMap;
use std::sync::Arc;

use opentaskbar_core::i18n as loc;
use opentaskbar_platform::power_mode::{
    GUID_PLAN_BALANCED, GUID_PLAN_HIGH_PERFORMANCE, GUID_PLAN_POWER_SAVER,
    GUID_PLAN_ULTIMATE_PERFORMANCE, Guid128, PowerMode, PowerModeBackend, PowerModeError,
    PowerModeSnapshot, PowerSource, SystemPowerModeBackend,
};
use opentaskbar_ui::chip_spec::{PowerModeChipLevel, WidgetChipSpec};
use opentaskbar_ui::flyout::{
    FlyoutBlock, FlyoutSpec, LiveEvent, LiveOutcome, POWER_MODE_PANEL_WIDTH_DIPS,
    PowerModePanelSpec, PowerModeRow,
};

pub const ACTION_TAB_BATTERY: u32 = 1;
pub const ACTION_TAB_PLUGGED: u32 = 2;
pub const ACTION_MODE_BASE: u32 = 10;
pub const ACTION_PLAN_BASE: u32 = 100;
pub const ACTION_MORE_SETTINGS: u32 = 20;
pub const ACTION_EXPAND: u32 = 21;
pub const ACTION_SWITCH: u32 = 22;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct PlanSettings {
    pub pins: Vec<Guid128>,
    pub uses: HashMap<Guid128, u64>,
}

impl JsonDocument for PlanSettings {
    fn to_json(&self) -> String {
        let pins: Vec<_> = self.pins.iter().map(ToString::to_string).collect();
        let uses: std::collections::BTreeMap<_, _> = self
            .uses
            .iter()
            .map(|(id, n)| (id.to_string(), *n))
            .collect();
        serde_json::json!({"pins":pins,"uses":uses}).to_string()
    }
    fn from_json(text: &str) -> Option<Self> {
        let doc: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut settings = Self::default();
        for raw in doc.get("pins")?.as_array()? {
            if let Some(id) = raw.as_str().and_then(Guid128::parse_str)
                && !settings.pins.contains(&id)
            {
                settings.pins.push(id);
            }
        }
        for (raw, count) in doc.get("uses")?.as_object()? {
            if let (Some(id), Some(n)) = (Guid128::parse_str(raw), count.as_u64()) {
                settings.uses.insert(id, n);
            }
        }
        Some(settings)
    }
}

impl PlanSettings {
    fn next(&self, active: Option<Guid128>) -> Option<Guid128> {
        let index = self
            .pins
            .iter()
            .position(|id| Some(*id) == active)
            .map_or(0, |i| i + 1);
        self.pins.get(index).or_else(|| self.pins.first()).copied()
    }
}

/// Maps platform [`PowerMode`] to UI [`PowerModeChipLevel`].
#[must_use]
pub const fn chip_level_for(mode: PowerMode) -> PowerModeChipLevel {
    match mode {
        PowerMode::BestEfficiency => PowerModeChipLevel::Efficiency,
        PowerMode::Balanced => PowerModeChipLevel::Balanced,
        PowerMode::BestPerformance => PowerModeChipLevel::Performance,
    }
}

/// Maps a power plan GUID to a representative gauge needle ratio in `[0.0, 1.0]`.
#[must_use]
pub fn plan_gauge_ratio(id: Guid128) -> f32 {
    match id {
        GUID_PLAN_POWER_SAVER => PowerMode::BestEfficiency.gauge_ratio(),
        GUID_PLAN_HIGH_PERFORMANCE | GUID_PLAN_ULTIMATE_PERFORMANCE => {
            PowerMode::BestPerformance.gauge_ratio()
        }
        GUID_PLAN_BALANCED => PowerMode::Balanced.gauge_ratio(),
        _ => 0.66,
    }
}

#[must_use]
const fn short_mode_key(mode: PowerMode) -> &'static str {
    match mode {
        PowerMode::BestEfficiency => "PowerModeShortEfficiency",
        PowerMode::Balanced => "PowerModeShortBalanced",
        PowerMode::BestPerformance => "PowerModeShortPerformance",
    }
}

#[must_use]
const fn full_mode_key(mode: PowerMode) -> &'static str {
    match mode {
        PowerMode::BestEfficiency => "PowerModeEfficiency",
        PowerMode::Balanced => "PowerModeBalanced",
        PowerMode::BestPerformance => "PowerModePerformance",
    }
}

#[must_use]
const fn source_label_key(source: PowerSource) -> &'static str {
    match source {
        PowerSource::OnBattery => "PowerModeOnBattery",
        PowerSource::PluggedIn => "PowerModePluggedIn",
    }
}

/// Cached formatted strings keyed by `(revision, language)` so hot paths avoid
/// re-formatting or re-querying locale catalogs every frame.
#[derive(Debug, Default)]
struct FormattedCache {
    revision: u64,
    language: &'static str,
    pill_label: Arc<str>,
    full_label: Arc<str>,
    plan_label: Option<Arc<str>>,
    tooltip: String,
    active_mode_full: String,
    source_label: String,
    source_label_arc: Arc<str>,
}

/// Stateful controller owning the latest power mode snapshot and injectable backend.
pub struct PowerModeController {
    backend: Arc<dyn PowerModeBackend>,
    snapshot: Option<PowerModeSnapshot>,
    revision: u64,
    cache: FormattedCache,
    settings: PlanSettings,
    settings_path: Option<std::path::PathBuf>,
}

/// Fail-closed power mode backend for isolated preview runtimes: performs no
/// Windows power API calls and refuses mutations.
pub struct DisabledPowerModeBackend;

impl PowerModeBackend for DisabledPowerModeBackend {
    fn snapshot(&self) -> PowerModeSnapshot {
        PowerModeSnapshot::default()
    }

    fn set_power_mode(&self, _source: PowerSource, _mode: PowerMode) -> Result<(), PowerModeError> {
        Err(PowerModeError::Unavailable)
    }

    fn set_active_plan(&self, _id: Guid128) -> Result<(), PowerModeError> {
        Err(PowerModeError::Unavailable)
    }
}

/// Ephemeral in-memory power mode backend for seeded Preview Studio sessions.
/// Never calls Windows power APIs and discards all changes on drop.
pub struct PreviewPowerModeBackend {
    state: std::sync::Mutex<PowerModeSnapshot>,
}

impl PreviewPowerModeBackend {
    #[must_use]
    pub fn new(snapshot: PowerModeSnapshot) -> Self {
        Self {
            state: std::sync::Mutex::new(snapshot),
        }
    }
}

impl PowerModeBackend for PreviewPowerModeBackend {
    fn snapshot(&self) -> PowerModeSnapshot {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_power_mode(&self, source: PowerSource, mode: PowerMode) -> Result<(), PowerModeError> {
        let mut snap = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match source {
            PowerSource::OnBattery => snap.battery_mode = mode,
            PowerSource::PluggedIn => snap.plugged_in_mode = mode,
        }
        if snap.source == source {
            snap.effective_mode = mode;
        }
        drop(snap);
        Ok(())
    }

    fn set_active_plan(&self, id: Guid128) -> Result<(), PowerModeError> {
        let mut snap = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !snap.plans.iter().any(|p| p.id == id) {
            return Err(PowerModeError::Unavailable);
        }
        snap.active_plan = Some(id);
        for plan in &mut snap.plans {
            plan.is_active = plan.id == id;
        }
        drop(snap);
        Ok(())
    }
}

impl Default for PowerModeController {
    fn default() -> Self {
        Self {
            settings_path: Some(local_store::data_path("power-mode-settings.json")),
            ..Self::new(Arc::new(SystemPowerModeBackend::new()))
        }
    }
}

impl PowerModeController {
    /// Constructs a controller with an explicit [`PowerModeBackend`] (mockable in tests).
    #[must_use]
    pub fn new(backend: Arc<dyn PowerModeBackend>) -> Self {
        Self {
            backend,
            snapshot: None,
            revision: 0,
            cache: FormattedCache::default(),
            settings: PlanSettings::default(),
            settings_path: None,
        }
    }

    fn save_settings(&self) {
        if let Some(path) = &self.settings_path
            && let Err(error) = local_store::write(path, &self.settings.to_json())
        {
            opentaskbar_core::log::warn(format!("Saving power mode settings failed: {error}"));
        }
    }

    fn toggle_pin(&mut self, id: Guid128) {
        if let Some(i) = self.settings.pins.iter().position(|p| *p == id) {
            self.settings.pins.remove(i);
        } else {
            self.settings.pins.push(id);
        }
        self.revision = self.revision.wrapping_add(1);
        self.save_settings();
    }

    pub fn cycle(&mut self) -> Result<(), PowerModeError> {
        self.refresh();
        let snap = self.ensure_snapshot();
        if snap.plans.is_empty() {
            return Err(PowerModeError::Unavailable);
        }
        let active = snap.active_plan;
        let id = self
            .settings
            .next(active)
            .ok_or(PowerModeError::Unavailable)?;
        self.set_active_plan(id)
    }

    pub fn panel(&mut self, session: &mut PowerModeFlyoutSession) -> FlyoutSpec {
        self.ensure_snapshot();
        session.settings = self.settings.clone();
        let snap = self.ensure_snapshot();
        for plan in &snap.plans {
            if !session.ids.contains(&plan.id) {
                session.ids.push(plan.id);
            }
        }
        build_power_mode_flyout(snap, session)
    }

    /// Returns the monotonic snapshot revision (bumped on every state change).
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Lazily initializes the cached snapshot once; subsequent calls perform zero OS syscalls.
    pub fn ensure_snapshot(&mut self) -> &PowerModeSnapshot {
        if self.snapshot.is_none() {
            self.refresh();
        }
        // SAFETY/INVARIANT: populated immediately above when `None`.
        self.snapshot.as_ref().unwrap_or_else(|| {
            static EMPTY: std::sync::OnceLock<PowerModeSnapshot> = std::sync::OnceLock::new();
            EMPTY.get_or_init(PowerModeSnapshot::default)
        })
    }

    /// Queries the backend immediately (invoked only from OS power notifications or user actions).
    /// Returns `true` when the snapshot changed.
    pub fn refresh(&mut self) -> bool {
        if let Some(path) = &self.settings_path
            && self.snapshot.is_none()
        {
            self.settings = local_store::read(path)
                .and_then(|s| PlanSettings::from_json(&s))
                .unwrap_or_default();
        }
        let mut next = self.backend.snapshot();
        let mut seen = std::collections::HashSet::new();
        next.plans.retain(|p| seen.insert(p.id));
        if !seen.is_empty() {
            let before = self.settings.pins.len() + self.settings.uses.len();
            self.settings.pins.retain(|id| seen.contains(id));
            self.settings.uses.retain(|id, _| seen.contains(id));
            if before != self.settings.pins.len() + self.settings.uses.len() {
                self.save_settings();
            }
        }
        let changed = self.snapshot.as_ref() != Some(&next);
        self.snapshot = Some(next);
        if changed || self.revision == 0 {
            self.revision = self.revision.wrapping_add(1).max(1);
        }
        changed
    }

    /// Drops cached state when the widget is turned off in Settings.
    pub fn clear_cached(&mut self) {
        self.snapshot = None;
        self.revision = 0;
        self.cache = FormattedCache::default();
    }

    /// Sets the power mode overlay for `source` and refreshes the cached snapshot.
    pub fn set_power_mode(
        &mut self,
        source: PowerSource,
        mode: PowerMode,
    ) -> Result<(), PowerModeError> {
        let res = self.backend.set_power_mode(source, mode);
        let _ = self.refresh();
        res
    }

    /// Activates the power plan `plan_id` and refreshes the cached snapshot.
    pub fn set_active_plan(&mut self, plan_id: Guid128) -> Result<(), PowerModeError> {
        let res = self.backend.set_active_plan(plan_id);
        if res.is_ok() {
            let n = self.settings.uses.entry(plan_id).or_default();
            *n = n.saturating_add(1);
            self.save_settings();
        }
        let _ = self.refresh();
        res
    }

    /// Populates the revision/language string cache only when invalidated.
    fn ensure_formatted_cache(&mut self) {
        let _ = self.ensure_snapshot();
        let lang = loc::language();
        if self.cache.revision == self.revision && self.cache.language == lang {
            return;
        }
        let Some(snap) = self.snapshot.as_ref() else {
            return;
        };
        let active_mode = snap.active_mode();
        let pill_label = if let Some(plan) = snap
            .plans
            .iter()
            .find(|p| p.is_active && self.settings.pins.contains(&p.id))
        {
            plan.name.chars().take(24).collect()
        } else if snap.available {
            loc::t(short_mode_key(active_mode)).to_owned()
        } else {
            "–".to_owned()
        };
        let active_mode_full = if snap.available {
            loc::t(full_mode_key(active_mode)).to_owned()
        } else {
            loc::t("PowerModeUnavailable").to_owned()
        };
        let source_label = loc::t(source_label_key(snap.source)).to_owned();
        let tooltip = if !snap.available {
            loc::t("PowerModeUnavailable").to_owned()
        } else if let Some(active_plan) = snap.plans.iter().find(|p| p.is_active) {
            loc::t(
                loc::Key::PowerModeTooltipFormat
                    .args(&[active_mode_full.as_str(), active_plan.name.as_str()]),
            )
        } else {
            loc::t(
                loc::Key::PowerModeTooltipFormat
                    .args(&[active_mode_full.as_str(), source_label.as_str()]),
            )
        };

        let active_plan_name = snap
            .plans
            .iter()
            .find(|p| p.is_active)
            .map(|p| p.name.chars().take(24).collect::<String>());
        let pill_label_arc: Arc<str> = pill_label.into();
        let full_label_arc: Arc<str> = if snap.available {
            active_mode_full.as_str().into()
        } else {
            "–".into()
        };
        let plan_label_arc: Option<Arc<str>> = active_plan_name.map(Into::into);
        let source_label_arc: Arc<str> = source_label.as_str().into();

        self.cache = FormattedCache {
            revision: self.revision,
            language: lang,
            pill_label: pill_label_arc,
            full_label: full_label_arc,
            plan_label: plan_label_arc,
            tooltip,
            active_mode_full,
            source_label,
            source_label_arc,
        };
    }

    /// Builds the dock pill [`WidgetChipSpec`] using only cached in-memory state and defaults.
    pub fn chip_spec(&mut self) -> WidgetChipSpec {
        self.chip_spec_for(&opentaskbar_core::settings::DockSettings::default())
    }

    /// Builds the dock pill [`WidgetChipSpec`] honoring opt-in appearance, label mode,
    /// and color emphasis settings without extra OS queries.
    pub fn chip_spec_for(
        &mut self,
        settings: &opentaskbar_core::settings::DockSettings,
    ) -> WidgetChipSpec {
        use opentaskbar_core::settings::PowerModeLabelMode;
        self.ensure_formatted_cache();
        let (mode, available) = self
            .snapshot
            .as_ref()
            .map_or((PowerMode::Balanced, false), |s| {
                let mode = match s.active_plan.filter(|id| self.settings.pins.contains(id)) {
                    Some(GUID_PLAN_POWER_SAVER) => PowerMode::BestEfficiency,
                    Some(GUID_PLAN_HIGH_PERFORMANCE | GUID_PLAN_ULTIMATE_PERFORMANCE) => {
                        PowerMode::BestPerformance
                    }
                    Some(_) => PowerMode::Balanced,
                    None => s.active_mode(),
                };
                (mode, s.available)
            });
        let label = match settings.power_mode_label_mode.resolved() {
            PowerModeLabelMode::Short | PowerModeLabelMode::Unknown => {
                self.cache.pill_label.clone()
            }
            PowerModeLabelMode::Full => self.cache.full_label.clone(),
            PowerModeLabelMode::Plan => self
                .cache
                .plan_label
                .clone()
                .unwrap_or_else(|| self.cache.pill_label.clone()),
        };
        WidgetChipSpec::PowerMode {
            mode: chip_level_for(mode),
            appearance: settings.power_mode_appearance.resolved(),
            color_emphasis: settings.power_mode_color_emphasis,
            label,
            source_label: self.cache.source_label_arc.clone(),
            available,
        }
    }

    /// Cached hover tooltip string (zero allocations once cached for the current revision & locale).
    pub fn tooltip(&mut self) -> &str {
        self.ensure_formatted_cache();
        &self.cache.tooltip
    }

    /// Cached full active mode label (for Dynamic Island details).
    pub fn active_mode_label(&mut self) -> &str {
        self.ensure_formatted_cache();
        &self.cache.active_mode_full
    }

    /// Cached current power source label (`On battery` / `Plugged in`).
    pub fn source_label(&mut self) -> &str {
        self.ensure_formatted_cache();
        &self.cache.source_label
    }
}

/// Ephemeral UI state of one open Power Mode flyout session.
#[derive(Debug, Clone, Default)]
pub struct PowerModeFlyoutSession {
    pub expanded: bool,
    pub settings: PlanSettings,
    pub ids: Vec<Guid128>,
    /// User-selected source tab (`None` tracks the live AC/DC power source automatically).
    pub viewed_source: Option<PowerSource>,
    /// Last live power source observed so plugging/unplugging automatically switches tabs.
    pub last_live_source: Option<PowerSource>,
    /// Optional graceful-degradation banner from the last failed write action.
    pub status_error: Option<PowerModeError>,
}

impl PowerModeFlyoutSession {
    /// Resolves which power source's modes are displayed (`PluggedIn` on battery-less desktops).
    #[must_use]
    pub fn effective_source(&self, snap: &PowerModeSnapshot) -> PowerSource {
        if !snap.has_battery {
            PowerSource::PluggedIn
        } else {
            self.viewed_source.unwrap_or(snap.source)
        }
    }
}

/// Builds the complete declarative Power Mode flyout [`FlyoutSpec`].
#[must_use]
pub fn build_power_mode_flyout(
    snap: &PowerModeSnapshot,
    session: &PowerModeFlyoutSession,
) -> FlyoutSpec {
    let viewed = session.effective_source(snap);
    let active_mode = snap.mode_for_source(viewed);

    let modes: Vec<PowerModeRow> = PowerMode::ALL
        .iter()
        .enumerate()
        .map(|(i, &mode)| {
            let label = loc::t(full_mode_key(mode)).to_owned();
            let active = snap.available && active_mode == mode;
            let a11y_name = if active {
                loc::t(loc::Key::PowerModeA11yActive.arg(&label))
            } else {
                label.clone()
            };
            PowerModeRow {
                id: ACTION_MODE_BASE + i as u32,
                pin: None,
                label,
                gauge_ratio: mode.gauge_ratio(),
                active,
                enabled: snap.overlay_supported,
                a11y_name,
            }
        })
        .collect();

    let mut plans: Vec<PowerModeRow> = snap
        .plans
        .iter()
        .enumerate()
        .map(|(i, plan)| {
            let a11y_name = if plan.is_active {
                loc::t(loc::Key::PowerModeA11yActive.arg(&plan.name))
            } else {
                plan.name.clone()
            };
            PowerModeRow {
                id: ACTION_PLAN_BASE
                    + session
                        .ids
                        .iter()
                        .position(|id| *id == plan.id)
                        .unwrap_or(i) as u32,
                pin: Some(session.settings.pins.contains(&plan.id)),
                label: plan.name.clone(),
                gauge_ratio: plan_gauge_ratio(plan.id),
                active: plan.is_active,
                enabled: true,
                a11y_name,
            }
        })
        .collect();

    plans.sort_by_key(|row| {
        let index = (row.id - ACTION_PLAN_BASE) as usize;
        let id = session
            .ids
            .get(index)
            .copied()
            .unwrap_or_else(|| snap.plans[index].id);
        (
            session
                .settings
                .pins
                .iter()
                .position(|p| *p == id)
                .unwrap_or(usize::MAX),
            std::cmp::Reverse(session.settings.uses.get(&id).copied().unwrap_or_default()),
        )
    });
    let limit = if snap.overlay_supported {
        session.settings.pins.len()
    } else {
        session.settings.pins.len().max(4)
    };
    let action = |id: u32, key: &str| {
        let label = loc::t(key).to_owned();
        PowerModeRow {
            id,
            pin: None,
            a11y_name: label.clone(),
            label,
            gauge_ratio: 0.5,
            active: false,
            enabled: true,
        }
    };
    if plans.len() > limit {
        if !session.expanded {
            plans.truncate(limit);
        }
        plans.push(action(
            ACTION_EXPAND,
            if session.expanded {
                "PowerModeCollapse"
            } else {
                "PowerModeExpand"
            },
        ));
    }
    if !session.settings.pins.is_empty() {
        plans.push(action(ACTION_SWITCH, "PowerModeSwitch"));
    }
    let status_note = match session.status_error {
        Some(PowerModeError::AccessDenied) => Some(loc::t("PowerModeAccessDenied").to_owned()),
        Some(PowerModeError::Unavailable | PowerModeError::Failed(_)) => {
            Some(loc::t("PowerModeOverlayUnsupported").to_owned())
        }
        None if !snap.overlay_supported => Some(loc::t("PowerModeOverlayUnsupported").to_owned()),
        None => None,
    };

    let panel = PowerModePanelSpec {
        title: loc::t("WidgetPowerMode").to_owned(),
        has_battery: snap.has_battery,
        viewing_battery: snap.has_battery && viewed == PowerSource::OnBattery,
        live_on_battery: snap.has_battery && snap.source == PowerSource::OnBattery,
        battery_tab_id: ACTION_TAB_BATTERY,
        plugged_tab_id: ACTION_TAB_PLUGGED,
        battery_tab_label: loc::t("PowerModeOnBattery").to_owned(),
        plugged_tab_label: loc::t("PowerModePluggedIn").to_owned(),
        mode_section_label: loc::t(source_label_key(viewed)).to_owned(),
        header_gauge_ratio: active_mode.gauge_ratio(),
        modes,
        status_note,
        pin_label: loc::t("PowerModePin").to_owned(),
        unpin_label: loc::t("PowerModeUnpin").to_owned(),
        plan_section_label: loc::t("PowerModePlanSection").to_owned(),
        plans,
        empty_plans_label: loc::t("PowerModeNoPlans").to_owned(),
        more_settings_id: ACTION_MORE_SETTINGS,
        more_settings_label: loc::t("PowerModeMoreSettings").to_owned(),
    };

    FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: POWER_MODE_PANEL_WIDTH_DIPS,
        blocks: vec![FlyoutBlock::PowerModePanel(Box::new(panel))],
    }
}

/// Processes one interactive or notification event for an open Power Mode flyout.
///
/// `open_settings` is injected so tests never launch external system settings windows.
pub fn handle_power_mode_flyout_event(
    controller: &mut PowerModeController,
    session: &mut PowerModeFlyoutSession,
    event: LiveEvent,
    mut open_settings: impl FnMut(&str),
) -> LiveOutcome {
    match event {
        LiveEvent::Update => {
            let _ = controller.refresh();
            let snap = controller.ensure_snapshot().clone();
            if session.last_live_source != Some(snap.source) {
                session.last_live_source = Some(snap.source);
                session.viewed_source = None;
            }
            LiveOutcome::Update(controller.panel(session))
        }
        LiveEvent::Click(ACTION_TAB_BATTERY) => {
            let snap = controller.ensure_snapshot().clone();
            if snap.has_battery {
                session.viewed_source = Some(PowerSource::OnBattery);
                session.status_error = None;
                LiveOutcome::Update(controller.panel(session))
            } else {
                LiveOutcome::KeepOpen
            }
        }
        LiveEvent::Click(ACTION_TAB_PLUGGED) => {
            session.viewed_source = Some(PowerSource::PluggedIn);
            session.status_error = None;
            LiveOutcome::Update(controller.panel(session))
        }
        LiveEvent::Click(id) if (ACTION_MODE_BASE..ACTION_MODE_BASE + 3).contains(&id) => {
            let idx = (id - ACTION_MODE_BASE) as usize;
            let Some(&mode) = PowerMode::ALL.get(idx) else {
                return LiveOutcome::KeepOpen;
            };
            let snap = controller.ensure_snapshot().clone();
            let target_source = session.effective_source(&snap);
            match controller.set_power_mode(target_source, mode) {
                Ok(()) => session.status_error = None,
                Err(err) => session.status_error = Some(err),
            }
            LiveOutcome::Update(controller.panel(session))
        }
        LiveEvent::Click(ACTION_EXPAND) => {
            session.expanded = !session.expanded;
            LiveOutcome::Update(controller.panel(session))
        }
        LiveEvent::Click(ACTION_SWITCH) => {
            session.status_error = controller.cycle().err();
            LiveOutcome::Update(controller.panel(session))
        }
        LiveEvent::Click(id) if id & !POWER_PIN_BIT >= ACTION_PLAN_BASE => {
            let idx = ((id & !POWER_PIN_BIT) - ACTION_PLAN_BASE) as usize;
            if let Some(&plan_id) = session.ids.get(idx) {
                if id & POWER_PIN_BIT != 0 {
                    controller.toggle_pin(plan_id);
                    return LiveOutcome::Update(controller.panel(session));
                }
                match controller.set_active_plan(plan_id) {
                    Ok(()) => session.status_error = None,
                    Err(err) => session.status_error = Some(err),
                }
                LiveOutcome::Update(controller.panel(session))
            } else {
                LiveOutcome::KeepOpen
            }
        }
        LiveEvent::Click(ACTION_MORE_SETTINGS) => {
            open_settings("ms-settings:powersleep");
            LiveOutcome::Close
        }
        LiveEvent::Background => LiveOutcome::Unchanged,
        _ => LiveOutcome::KeepOpen,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use opentaskbar_platform::power_mode::PowerPlan;

    use super::*;

    struct MockPowerBackend {
        state: Mutex<PowerModeSnapshot>,
        mode_error: Mutex<Option<PowerModeError>>,
        plan_error: Mutex<Option<PowerModeError>>,
        snapshot_calls: std::sync::atomic::AtomicUsize,
    }

    impl MockPowerBackend {
        fn laptop() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(PowerModeSnapshot {
                    has_battery: true,
                    source: PowerSource::OnBattery,
                    battery_mode: PowerMode::Balanced,
                    plugged_in_mode: PowerMode::BestPerformance,
                    effective_mode: PowerMode::Balanced,
                    overlay_supported: true,
                    plans: vec![
                        PowerPlan {
                            id: GUID_PLAN_POWER_SAVER,
                            name: "Power saver".into(),
                            is_active: false,
                        },
                        PowerPlan {
                            id: GUID_PLAN_BALANCED,
                            name: "Balanced".into(),
                            is_active: true,
                        },
                        PowerPlan {
                            id: GUID_PLAN_HIGH_PERFORMANCE,
                            name: "High performance".into(),
                            is_active: false,
                        },
                    ],
                    active_plan: Some(GUID_PLAN_BALANCED),
                    available: true,
                }),
                mode_error: Mutex::new(None),
                plan_error: Mutex::new(None),
                snapshot_calls: std::sync::atomic::AtomicUsize::new(0),
            })
        }

        fn desktop_with_ultimate() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(PowerModeSnapshot {
                    has_battery: false,
                    source: PowerSource::PluggedIn,
                    battery_mode: PowerMode::Balanced,
                    plugged_in_mode: PowerMode::BestPerformance,
                    effective_mode: PowerMode::BestPerformance,
                    overlay_supported: true,
                    plans: vec![
                        PowerPlan {
                            id: GUID_PLAN_BALANCED,
                            name: "Balanced".into(),
                            is_active: false,
                        },
                        PowerPlan {
                            id: GUID_PLAN_HIGH_PERFORMANCE,
                            name: "High performance".into(),
                            is_active: false,
                        },
                        PowerPlan {
                            id: GUID_PLAN_ULTIMATE_PERFORMANCE,
                            name: "Ultimate Performance".into(),
                            is_active: true,
                        },
                    ],
                    active_plan: Some(GUID_PLAN_ULTIMATE_PERFORMANCE),
                    available: true,
                }),
                mode_error: Mutex::new(None),
                plan_error: Mutex::new(None),
                snapshot_calls: std::sync::atomic::AtomicUsize::new(0),
            })
        }
    }

    impl PowerModeBackend for MockPowerBackend {
        fn snapshot(&self) -> PowerModeSnapshot {
            self.snapshot_calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.state.lock().unwrap().clone()
        }

        fn set_power_mode(
            &self,
            source: PowerSource,
            mode: PowerMode,
        ) -> Result<(), PowerModeError> {
            let err = *self.mode_error.lock().unwrap();
            if let Some(err) = err {
                return Err(err);
            }
            {
                let mut st = self.state.lock().unwrap();
                match source {
                    PowerSource::OnBattery => st.battery_mode = mode,
                    PowerSource::PluggedIn => st.plugged_in_mode = mode,
                }
                if st.source == source {
                    st.effective_mode = mode;
                }
            }
            Ok(())
        }

        fn set_active_plan(&self, plan_id: Guid128) -> Result<(), PowerModeError> {
            let err = *self.plan_error.lock().unwrap();
            if let Some(err) = err {
                return Err(err);
            }
            {
                let mut st = self.state.lock().unwrap();
                st.active_plan = Some(plan_id);
                for plan in &mut st.plans {
                    plan.is_active = plan.id == plan_id;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn settings_survive_controller_restart_and_prune_deleted_plans_on_disk() {
        let path = std::env::temp_dir().join(format!("otb-power-mode-{}.json", std::process::id()));
        let backend = MockPowerBackend::laptop();
        let load = || PowerModeController {
            settings_path: Some(path.clone()),
            ..PowerModeController::new(backend.clone())
        };
        let mut first = load();
        first.refresh();
        first.toggle_pin(GUID_PLAN_POWER_SAVER);
        first.cycle().unwrap();
        drop(first);
        let mut second = load();
        second.refresh();
        assert_eq!(second.settings.pins, [GUID_PLAN_POWER_SAVER]);
        assert_eq!(second.settings.uses[&GUID_PLAN_POWER_SAVER], 1);
        backend
            .state
            .lock()
            .unwrap()
            .plans
            .retain(|p| p.id != GUID_PLAN_POWER_SAVER);
        second.refresh();
        let saved = PlanSettings::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(saved, PlanSettings::default());
    }

    #[test]
    fn pins_round_trip_and_cycle_in_insertion_order() {
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());
        let mut session = PowerModeFlyoutSession::default();
        ctrl.panel(&mut session);
        for i in [2, 0] {
            handle_power_mode_flyout_event(
                &mut ctrl,
                &mut session,
                LiveEvent::Click((ACTION_PLAN_BASE + i) | POWER_PIN_BIT),
                |_| {},
            );
        }
        let saved = ctrl.settings.to_json();
        ctrl.settings = PlanSettings::from_json(&saved).unwrap();
        assert_eq!(
            ctrl.settings.pins,
            [GUID_PLAN_HIGH_PERFORMANCE, GUID_PLAN_POWER_SAVER]
        );
        for expected in [
            GUID_PLAN_HIGH_PERFORMANCE,
            GUID_PLAN_POWER_SAVER,
            GUID_PLAN_HIGH_PERFORMANCE,
        ] {
            ctrl.cycle().unwrap();
            assert_eq!(ctrl.ensure_snapshot().active_plan, Some(expected));
        }
        assert_eq!(ctrl.settings.uses[&GUID_PLAN_HIGH_PERFORMANCE], 2);
        assert_eq!(
            PlanSettings::from_json(&ctrl.settings.to_json()).unwrap(),
            ctrl.settings
        );
        backend
            .state
            .lock()
            .unwrap()
            .plans
            .retain(|p| p.id != GUID_PLAN_POWER_SAVER);
        ctrl.refresh();
        assert_eq!(ctrl.settings.pins, [GUID_PLAN_HIGH_PERFORMANCE]);
        assert!(!ctrl.settings.uses.contains_key(&GUID_PLAN_POWER_SAVER));
        ctrl.toggle_pin(GUID_PLAN_HIGH_PERFORMANCE);
        assert_eq!(ctrl.cycle(), Err(PowerModeError::Unavailable));
    }

    #[test]
    fn pins_precede_usage_and_duplicate_names_retain_distinct_actions() {
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());
        let mut session = PowerModeFlyoutSession::default();
        let mut custom = GUID_PLAN_POWER_SAVER;
        custom.data4[7] ^= 1;
        assert_ne!(
            plan_gauge_ratio(custom),
            plan_gauge_ratio(GUID_PLAN_POWER_SAVER)
        );
        {
            let mut snap = backend.state.lock().unwrap();
            for id in [
                custom,
                custom,
                Guid128::default(),
                GUID_PLAN_ULTIMATE_PERFORMANCE,
            ] {
                snap.plans.push(PowerPlan {
                    id,
                    name: "Balanced".into(),
                    is_active: false,
                });
            }
        }
        ctrl.refresh();
        ctrl.toggle_pin(GUID_PLAN_HIGH_PERFORMANCE);
        ctrl.toggle_pin(GUID_PLAN_POWER_SAVER);
        ctrl.set_active_plan(custom).unwrap();
        let spec = ctrl.panel(&mut session);
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!()
        };
        let ids: Vec<_> = panel.plans.iter().map(|p| p.id).collect();
        assert_eq!(ids, [102, 100, ACTION_EXPAND, ACTION_SWITCH]);
        let LiveOutcome::Update(expanded) = handle_power_mode_flyout_event(
            &mut ctrl,
            &mut session,
            LiveEvent::Click(ACTION_EXPAND),
            |_| {},
        ) else {
            panic!()
        };
        let FlyoutBlock::PowerModePanel(panel) = &expanded.blocks[0] else {
            panic!()
        };
        assert_eq!(panel.plans.iter().filter(|p| p.pin.is_some()).count(), 6);
        handle_power_mode_flyout_event(&mut ctrl, &mut session, LiveEvent::Click(104), |_| {});
        assert_eq!(ctrl.ensure_snapshot().active_plan, Some(Guid128::default()));
    }

    #[test]
    fn battery_and_plugged_in_modes_switch_independently() {
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());
        let mut session = PowerModeFlyoutSession::default();

        // Starts on battery -> Balanced.
        let init = build_power_mode_flyout(ctrl.ensure_snapshot(), &session);
        let FlyoutBlock::PowerModePanel(panel) = &init.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(panel.has_battery);
        assert!(panel.viewing_battery);
        assert_eq!(panel.active_mode_index(), Some(1));

        // Change battery mode to Best power efficiency.
        let outcome = handle_power_mode_flyout_event(
            &mut ctrl,
            &mut session,
            LiveEvent::Click(ACTION_MODE_BASE),
            |_| {},
        );
        let LiveOutcome::Update(spec) = outcome else {
            panic!("expected Update");
        };
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert_eq!(panel.active_mode_index(), Some(0));
        // Plugged-in mode stayed BestPerformance.
        assert_eq!(
            ctrl.ensure_snapshot().plugged_in_mode,
            PowerMode::BestPerformance
        );
        assert_eq!(
            ctrl.ensure_snapshot().battery_mode,
            PowerMode::BestEfficiency
        );

        // Switch tab to Plugged in -> shows BestPerformance active.
        let LiveOutcome::Update(spec) = handle_power_mode_flyout_event(
            &mut ctrl,
            &mut session,
            LiveEvent::Click(ACTION_TAB_PLUGGED),
            |_| {},
        ) else {
            panic!("expected Update");
        };
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(!panel.viewing_battery);
        assert_eq!(panel.active_mode_index(), Some(2));
    }

    #[test]
    fn desktop_hides_battery_section_and_only_shows_existing_plans() {
        let desktop_backend = MockPowerBackend::desktop_with_ultimate();
        let mut desktop_ctrl = PowerModeController::new(desktop_backend);
        let mut session = PowerModeFlyoutSession::default();
        let collapsed = build_power_mode_flyout(desktop_ctrl.ensure_snapshot(), &session);
        assert!(
            matches!(&collapsed.blocks[0], FlyoutBlock::PowerModePanel(p) if p.plans.len() == 1 && p.plans[0].id == ACTION_EXPAND)
        );
        session.expanded = true;
        let spec = build_power_mode_flyout(desktop_ctrl.ensure_snapshot(), &session);
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(!panel.has_battery);
        assert!(!panel.viewing_battery);
        assert_eq!(panel.plans.len(), 4);
        assert!(
            panel
                .plans
                .iter()
                .any(|p| p.label == "Ultimate Performance" && p.active)
        );

        // Laptop fixture does NOT have Ultimate Performance -> must not appear.
        let laptop_backend = MockPowerBackend::laptop();
        let mut laptop_ctrl = PowerModeController::new(laptop_backend);
        let laptop_spec = build_power_mode_flyout(laptop_ctrl.ensure_snapshot(), &session);
        let FlyoutBlock::PowerModePanel(lpanel) = &laptop_spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(!lpanel.plans.iter().any(|p| p.label.contains("Ultimate")));
    }

    #[test]
    fn access_denied_and_more_settings_fail_or_close_gracefully() {
        let backend = MockPowerBackend::laptop();
        *backend.mode_error.lock().unwrap() = Some(PowerModeError::AccessDenied);
        let mut ctrl = PowerModeController::new(backend.clone());
        let mut session = PowerModeFlyoutSession::default();

        let LiveOutcome::Update(spec) = handle_power_mode_flyout_event(
            &mut ctrl,
            &mut session,
            LiveEvent::Click(ACTION_MODE_BASE + 2),
            |_| {},
        ) else {
            panic!("expected Update with error banner");
        };
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(panel.status_note.is_some());

        let mut launched = String::new();
        let close = handle_power_mode_flyout_event(
            &mut ctrl,
            &mut session,
            LiveEvent::Click(ACTION_MORE_SETTINGS),
            |uri| launched = uri.to_owned(),
        );
        assert!(matches!(close, LiveOutcome::Close));
        assert_eq!(launched, "ms-settings:powersleep");
    }

    #[test]
    fn repeated_hot_path_queries_hit_cache_without_extra_backend_calls() {
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());
        for _ in 0..200 {
            let spec = ctrl.chip_spec();
            assert!(matches!(
                spec,
                WidgetChipSpec::PowerMode {
                    mode: PowerModeChipLevel::Balanced,
                    available: true,
                    ..
                }
            ));
            let _ = ctrl.tooltip();
        }
        assert_eq!(
            backend
                .snapshot_calls
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
    }

    #[test]
    fn external_notification_updates_viewed_source_and_pill_state() {
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());
        let mut session = PowerModeFlyoutSession {
            last_live_source: Some(PowerSource::OnBattery),
            viewed_source: Some(PowerSource::OnBattery),
            status_error: None,
            ..Default::default()
        };
        // Simulate plugging into AC externally.
        {
            let mut st = backend.state.lock().unwrap();
            st.source = PowerSource::PluggedIn;
            st.effective_mode = st.plugged_in_mode;
        }
        let LiveOutcome::Update(spec) =
            handle_power_mode_flyout_event(&mut ctrl, &mut session, LiveEvent::Update, |_| {})
        else {
            panic!("expected Update");
        };
        let FlyoutBlock::PowerModePanel(panel) = &spec.blocks[0] else {
            panic!("expected PowerModePanel");
        };
        assert!(!panel.viewing_battery);
        assert_eq!(panel.active_mode_index(), Some(2));
        assert!(matches!(
            ctrl.chip_spec(),
            WidgetChipSpec::PowerMode {
                mode: PowerModeChipLevel::Performance,
                ..
            }
        ));
    }

    #[test]
    fn chip_spec_for_honors_appearance_label_mode_and_emphasis_without_extra_queries() {
        use opentaskbar_core::settings::{DockSettings, PowerModeAppearance, PowerModeLabelMode};
        let backend = MockPowerBackend::laptop();
        let mut ctrl = PowerModeController::new(backend.clone());

        let mut settings = DockSettings::default();
        for appearance in PowerModeAppearance::ALL {
            settings.power_mode_appearance = appearance;
            settings.power_mode_color_emphasis = true;
            for label_mode in [
                PowerModeLabelMode::Short,
                PowerModeLabelMode::Full,
                PowerModeLabelMode::Plan,
            ] {
                settings.power_mode_label_mode = label_mode;
                let spec = ctrl.chip_spec_for(&settings);
                assert!(matches!(
                    spec,
                    WidgetChipSpec::PowerMode {
                        appearance: actual,
                        color_emphasis: true,
                        ref label,
                        ref source_label,
                        available: true,
                        ..
                    } if actual == appearance && !label.is_empty() && !source_label.is_empty()
                ));
            }
        }
        assert_eq!(
            backend
                .snapshot_calls
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
    }

    #[test]
    fn long_power_plan_name_truncates_and_keeps_opt_in_widths_bounded() {
        use opentaskbar_core::settings::{DockSettings, PowerModeAppearance, PowerModeLabelMode};
        let backend = MockPowerBackend::laptop();
        {
            let mut snap = backend.state.lock().expect("lock");
            if let Some(plan) = snap.plans.iter_mut().find(|p| p.is_active) {
                plan.name = "Ultimate Custom Workstation Performance Plan 2026".to_owned();
            }
        }
        let mut ctrl = PowerModeController::new(backend);
        let mut settings = DockSettings {
            power_mode_label_mode: PowerModeLabelMode::Plan,
            ..Default::default()
        };

        for appearance in PowerModeAppearance::ALL {
            settings.power_mode_appearance = appearance;
            let spec = ctrl.chip_spec_for(&settings);
            if let WidgetChipSpec::PowerMode { ref label, .. } = spec {
                assert!(label.chars().count() <= 24);
            } else {
                panic!("expected PowerMode spec");
            }
            let width = spec
                .count_chip_width_with(|text, size, _, _| Some(text.chars().count() as f32 * size))
                .expect("power mode chip width");
            if appearance != PowerModeAppearance::GaugeLabel {
                assert!(
                    width <= 230.0,
                    "opt-in appearance {appearance:?} width {width} should stay bounded"
                );
            }
        }
    }
}
