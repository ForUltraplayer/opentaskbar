//! Keep Awake (Caffeine) widget: a session state machine that owns the single
//! `SetThreadExecutionState` request, plus the chip label and flyout builders.
//!
//! The session always starts Off on launch. A running session holds a
//! [`KeepAwakeRequest`]; turning it off, reaching the timed deadline or dropping the
//! runtime releases the request, so the PC can never stay stuck awake.

use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{AWAKE_DURATION_PRESETS, DockSettings};
use opentaskbar_platform::keep_awake::{KeepAwakeRequest, KeepAwakeScope};

use opentaskbar_design::Rgb;
use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
use opentaskbar_ui::flyout::FlyoutButton;
use opentaskbar_ui::flyout::{FlyoutBlock, FlyoutSpec};

/// Minutes added by the flyout quick-extend action.
pub const AWAKE_EXTEND_MINUTES: u32 = 15;
/// Segoe Fluent Icons "Cafe" glyph shared by the chip, flyout and settings card.
pub const AWAKE_GLYPH: u16 = 0xEC32;
/// String form of [`AWAKE_GLYPH`] for text-based renderers.
pub const AWAKE_GLYPH_STR: &str = "\u{EC32}";

/// Width of the coffee-cup glyph slot in DIPs.
pub const CHIP_ICON_WIDTH: f32 = 16.0;
/// Gap between the coffee-cup glyph and the text in DIPs.
pub const CHIP_ICON_TEXT_GAP: f32 = 6.0;
/// Gap between the OFF label and the inline toggle switch in DIPs.
pub const CHIP_TEXT_SWITCH_GAP: f32 = 7.0;

/// Horizontal padding shared equally by the left and right edges of the chip.
#[must_use]
pub fn chip_side_pad(height: f32) -> f32 {
    if height <= 42.0 { 10.0 } else { 12.0 }
}

/// Width of the inline toggle switch shown in the OFF state.
#[must_use]
pub fn chip_switch_width(height: f32) -> f32 {
    if height <= 42.0 { 24.0 } else { 26.0 }
}

/// Exact content width of the Keep Awake chip without side padding.
///
/// - **OFF**: icon + gap + label + gap + toggle switch.
/// - **ON** (timed or unlimited): icon + gap + remaining duration / `∞` (no switch, no extra label).
#[must_use]
pub fn chip_content_width(mood: CaffeineMood, text_width: f32, height: f32) -> f32 {
    let text_width = text_width.max(0.0);
    let base = CHIP_ICON_WIDTH + CHIP_ICON_TEXT_GAP + text_width;
    if mood.is_active() {
        base
    } else {
        base + CHIP_TEXT_SWITCH_GAP + chip_switch_width(height)
    }
}

/// Total horizontal chip width: exact content width plus equal side padding,
/// leaving zero dead space or trailing slack in every state.
#[must_use]
pub fn chip_width_for(mood: CaffeineMood, text_width: f32, height: f32) -> f32 {
    let pad = chip_side_pad(height);
    pad + chip_content_width(mood, text_width, height) + pad
}

/// Coffee-cup glyph colour for the dock/island chip:
/// - **OFF**: muted secondary ink.
/// - **Timed ON**: theme yellow/warning accent.
/// - **Unlimited ON**: clearly red danger accent.
#[must_use]
pub fn chip_icon_color(mood: CaffeineMood, is_dark: bool) -> Rgb {
    let pal = opentaskbar_design::active_palette(is_dark);
    match mood {
        CaffeineMood::Off => pal.text_secondary,
        CaffeineMood::ActiveTimed => pal.warning,
        CaffeineMood::ActiveIndefinite => pal.danger,
    }
}

/// The compact icon-only chip has no switch target.
pub fn chip_switch_bounds(width: f32, height: f32) -> Option<(f32, f32, f32, f32)> {
    if width < 56.0 {
        return None;
    }
    let pad = chip_side_pad(height);
    let w = chip_switch_width(height);
    let h = if height <= 42.0 { 14.0 } else { 16.0 };
    let right = width - pad;
    Some((right - w, (height - h) * 0.5, right, (height + h) * 0.5))
}

/// Flyout action IDs.
pub const AWAKE_ACTION_TOGGLE: u32 = 1;
pub const AWAKE_ACTION_EXTEND: u32 = 2;
pub const AWAKE_ACTION_KEEP_DISPLAY: u32 = 10;
pub const AWAKE_ACTION_SYSTEM_ONLY: u32 = 11;
/// Duration presets use `AWAKE_ACTION_PRESET_BASE + index into AWAKE_DURATION_PRESETS`.
pub const AWAKE_ACTION_PRESET_BASE: u32 = 200;

pub use opentaskbar_ui::atmosphere::CaffeineMood;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AwakeState {
    Off,
    Timed {
        deadline: Instant,
        /// Preset that started the session (highlighted in the flyout).
        preset_minutes: u32,
    },
    Indefinite,
}

/// Pure Keep Awake session timeline. Time is always injected so tests stay deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwakeSession {
    state: AwakeState,
}

impl Default for AwakeSession {
    fn default() -> Self {
        Self {
            state: AwakeState::Off,
        }
    }
}

impl AwakeSession {
    /// Starts (or restarts) a session. `minutes == 0` means indefinite.
    pub fn start(&mut self, minutes: u32, now: Instant) {
        self.state = if minutes == 0 {
            AwakeState::Indefinite
        } else {
            AwakeState::Timed {
                deadline: now + minutes_duration(minutes),
                preset_minutes: minutes,
            }
        };
    }

    pub fn stop(&mut self) {
        self.state = AwakeState::Off;
    }

    /// Adds `minutes` to a timed session, or starts one when Off. Indefinite is unchanged.
    pub fn extend(&mut self, minutes: u32, now: Instant) {
        match &mut self.state {
            AwakeState::Off => self.start(minutes, now),
            AwakeState::Timed { deadline, .. } => {
                *deadline = (*deadline).max(now) + minutes_duration(minutes);
            }
            AwakeState::Indefinite => {}
        }
    }

    /// Ends a timed session whose deadline has passed. Returns `true` on that transition.
    pub fn expire_if_due(&mut self, now: Instant) -> bool {
        let due = matches!(self.state, AwakeState::Timed { deadline, .. } if now >= deadline);
        if due {
            self.state = AwakeState::Off;
        }
        due
    }

    pub fn is_active(&self) -> bool {
        self.state != AwakeState::Off
    }

    pub fn mood(&self) -> CaffeineMood {
        match self.state {
            AwakeState::Off => CaffeineMood::Off,
            AwakeState::Timed { .. } => CaffeineMood::ActiveTimed,
            AwakeState::Indefinite => CaffeineMood::ActiveIndefinite,
        }
    }

    /// Whole seconds left in a timed session (rounded up so `0` only appears at expiry).
    pub fn remaining_secs(&self, now: Instant) -> Option<u64> {
        match self.state {
            AwakeState::Timed { deadline, .. } => {
                let left = deadline.saturating_duration_since(now);
                Some(left.as_secs() + u64::from(left.subsec_nanos() > 0))
            }
            _ => None,
        }
    }

    /// Preset that started the running session (`Some(0)` while indefinite).
    pub fn preset_minutes(&self) -> Option<u32> {
        match self.state {
            AwakeState::Off => None,
            AwakeState::Timed { preset_minutes, .. } => Some(preset_minutes),
            AwakeState::Indefinite => Some(0),
        }
    }
}

fn minutes_duration(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

/// Read-only view rendered by the chip, island and flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwakeSnapshot {
    pub mood: CaffeineMood,
    pub remaining_secs: Option<u64>,
    pub preset_minutes: Option<u32>,
    pub keep_display: bool,
    pub default_minutes: u32,
}

/// Owns the session and its OS power request. Lives on the dock UI thread inside
/// `WidgetRuntime`, so the thread-affine execution state is set and cleared there.
#[derive(Debug, Default)]
pub struct AwakeController {
    session: AwakeSession,
    request: Option<KeepAwakeRequest>,
}

impl AwakeController {
    /// Starts a session with `minutes` (`0` = indefinite). If Windows rejects the power
    /// request the session stays Off so the UI never claims a block it does not hold.
    pub fn activate(&mut self, minutes: u32, keep_display: bool, now: Instant) -> bool {
        let scope = KeepAwakeScope::from_keep_display(keep_display);
        let held = if let Some(request) = self.request.as_mut() {
            request.set_scope(scope)
        } else {
            self.request = KeepAwakeRequest::acquire(scope);
            self.request.is_some()
        };
        if held {
            self.session.start(minutes, now);
        } else {
            opentaskbar_core::log::warn("Keep Awake: SetThreadExecutionState was rejected");
        }
        held
    }

    /// Ends the session and releases the power request.
    pub fn deactivate(&mut self) {
        self.session.stop();
        self.request = None;
    }

    /// Middle-click / primary action: Off starts the default duration, On turns off.
    pub fn toggle(&mut self, settings: &DockSettings, now: Instant) {
        if self.session.is_active() {
            self.deactivate();
        } else {
            self.activate(
                settings.awake_default_minutes,
                settings.awake_keep_display,
                now,
            );
        }
    }

    pub fn extend(&mut self, minutes: u32, keep_display: bool, now: Instant) {
        if self.session.is_active() {
            self.session.extend(minutes, now);
        } else {
            self.activate(minutes, keep_display, now);
        }
    }

    /// Expires a finished timed session and keeps the held scope in line with settings.
    /// Returns `true` when the visible state changed.
    pub fn tick(&mut self, settings: &DockSettings, now: Instant) -> bool {
        if self.session.expire_if_due(now) {
            self.request = None;
            return true;
        }
        if let Some(request) = self.request.as_mut() {
            let _ = request.set_scope(KeepAwakeScope::from_keep_display(
                settings.awake_keep_display,
            ));
        }
        false
    }

    pub fn is_active(&self) -> bool {
        self.session.is_active()
    }

    #[cfg(test)]
    /// Whether an OS power request is currently held.
    pub fn holds_request(&self) -> bool {
        self.request.is_some()
    }

    pub fn snapshot(&self, settings: &DockSettings, now: Instant) -> AwakeSnapshot {
        AwakeSnapshot {
            mood: self.session.mood(),
            remaining_secs: self.session.remaining_secs(now),
            preset_minutes: self.session.preset_minutes(),
            keep_display: settings.awake_keep_display,
            default_minutes: settings.awake_default_minutes,
        }
    }
}

/// Compact duration such as `42m`, `1h 15m`, `3h` or `∞` (`0` minutes).
pub fn duration_label(minutes: u64) -> String {
    if minutes == 0 {
        return "\u{221E}".to_owned();
    }
    let (hours, mins) = (minutes / 60, minutes % 60);
    match (hours, mins) {
        (0, m) => loc::t_fmt("AwakeMinutesShort", &[&m.to_string()]),
        (h, 0) => loc::t_fmt("AwakeHoursShort", &[&h.to_string()]),
        (h, m) => loc::t_fmt("AwakeHoursMinutesShort", &[&h.to_string(), &m.to_string()]),
    }
}

/// Minute-granular remaining label for chips and tiles; `None` while Off.
pub fn remaining_label(snapshot: &AwakeSnapshot) -> Option<String> {
    match snapshot.mood {
        CaffeineMood::Off => None,
        CaffeineMood::ActiveIndefinite => Some("\u{221E}".to_owned()),
        CaffeineMood::ActiveTimed => {
            let secs = snapshot.remaining_secs.unwrap_or(0);
            // Round up so a session never reads `0m` while it is still running.
            Some(duration_label(secs.div_ceil(60).max(1)))
        }
    }
}

/// `mm:ss` (or `h:mm:ss`) countdown for the flyout status badge.
pub fn countdown_clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Uppercase status line shown in the flyout header and island detail.
pub fn status_badge(snapshot: &AwakeSnapshot) -> String {
    match snapshot.mood {
        CaffeineMood::Off => loc::t("AwakeStatusSleeping"),
        CaffeineMood::ActiveIndefinite => loc::t("AwakeStatusIndefinite"),
        CaffeineMood::ActiveTimed => loc::t_fmt(
            "AwakeStatusActive",
            &[&countdown_clock(snapshot.remaining_secs.unwrap_or(0))],
        ),
    }
}

/// Mood accent used for the flyout icon well; AA-legible on both themes.
pub fn mood_accent(mood: CaffeineMood, is_dark: bool) -> Rgb {
    match (mood, is_dark) {
        (CaffeineMood::Off, true) => (0xa5, 0xb4, 0xcb),
        (CaffeineMood::Off, false) => (0x47, 0x55, 0x69),
        (CaffeineMood::ActiveTimed, true) => (0xfb, 0xbf, 0x24),
        (CaffeineMood::ActiveTimed, false) => (0x92, 0x40, 0x0e),
        (CaffeineMood::ActiveIndefinite, true) => opentaskbar_design::DARK.danger,
        (CaffeineMood::ActiveIndefinite, false) => opentaskbar_design::LIGHT.danger,
    }
}

/// Display and system telemetry tiles: `(label, value)` pairs.
pub fn status_tiles(snapshot: &AwakeSnapshot) -> Vec<(String, String)> {
    let active = snapshot.mood.is_active();
    vec![
        (
            loc::t("AwakeDisplay"),
            loc::t(if active && snapshot.keep_display {
                "AwakeDisplayKeptOn"
            } else {
                "AwakeDisplayMayDim"
            }),
        ),
        (
            loc::t("AwakeSystemSleep"),
            loc::t(if active {
                "AwakeSleepBlocked"
            } else {
                "AwakeSleepNormal"
            }),
        ),
        (
            loc::t("AwakeRemaining"),
            remaining_label(snapshot).unwrap_or_else(|| loc::t("AwakeRemainingOff")),
        ),
        (
            loc::t("AwakeDefaultDuration"),
            duration_label(u64::from(snapshot.default_minutes)),
        ),
    ]
}

pub fn build_awake_flyout(snapshot: &AwakeSnapshot, is_dark: bool) -> FlyoutSpec {
    let mood = snapshot.mood;
    let active = mood.is_active();
    let mut primary = vec![FlyoutButton::new(
        AWAKE_ACTION_TOGGLE,
        loc::t(if active {
            "AwakeTurnOff"
        } else {
            "AwakeStayAwake"
        }),
        true,
    )];
    if mood == CaffeineMood::ActiveTimed {
        primary.push(FlyoutButton::new(
            AWAKE_ACTION_EXTEND,
            loc::t_fmt("AwakeExtend", &[&AWAKE_EXTEND_MINUTES.to_string()]),
            false,
        ));
    }
    // While a session runs its own preset is highlighted; otherwise the saved default.
    let selected = snapshot.preset_minutes.unwrap_or(snapshot.default_minutes);
    let presets = AWAKE_DURATION_PRESETS
        .iter()
        .zip(AWAKE_ACTION_PRESET_BASE..)
        .map(|(&minutes, id)| {
            FlyoutButton::new(id, duration_label(u64::from(minutes)), minutes == selected)
        })
        .collect();
    FlyoutSpec {
        atmosphere: Some(SurfaceAtmosphere::Caffeine(mood)),
        title: String::new(),
        subtitle: None,
        width_dips: 318.0,
        blocks: vec![
            FlyoutBlock::HeroHeader {
                glyph: AWAKE_GLYPH,
                glyph_color: mood_accent(mood, is_dark),
                title: loc::t("WidgetAwake"),
                subtitle: Some(status_badge(snapshot)),
                right_value: Some(
                    remaining_label(snapshot).unwrap_or_else(|| loc::t("AwakeRemainingOff")),
                ),
            },
            FlyoutBlock::ButtonBar(primary),
            FlyoutBlock::Separator,
            FlyoutBlock::ButtonBar(presets),
            FlyoutBlock::MetricTiles(status_tiles(snapshot)),
            FlyoutBlock::IconToggleGrid(vec![
                (
                    AWAKE_ACTION_KEEP_DISPLAY,
                    0xE7F4,
                    loc::t("AwakeKeepDisplay"),
                    loc::t("AwakeDisplayKeptOn"),
                    snapshot.keep_display,
                ),
                (
                    AWAKE_ACTION_SYSTEM_ONLY,
                    0xE708,
                    loc::t("AwakeSystemOnly"),
                    loc::t("AwakeDisplayMayDim"),
                    !snapshot.keep_display,
                ),
            ]),
            FlyoutBlock::Note(loc::t("AwakeMiddleClickHint")),
        ],
    }
}

/// Preset minutes for a flyout preset action ID.
pub fn preset_for_action(id: u32) -> Option<u32> {
    let index = id.checked_sub(AWAKE_ACTION_PRESET_BASE)?;
    AWAKE_DURATION_PRESETS.get(index as usize).copied()
}

#[cfg(test)]
mod tests;
