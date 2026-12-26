//! Keep Awake (Caffeine) widget: a session state machine that owns the single
//! `SetThreadExecutionState` request, plus the chip label and flyout builders.
//!
//! The session always starts Off on launch. A running session holds a
//! [`KeepAwakeRequest`]; turning it off, reaching the timed deadline or dropping the
//! runtime releases the request, so the PC can never stay stuck awake.

use std::sync::{Arc, Mutex};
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

// The opt-in chip looks draw the same switch, so its geometry lives beside them.
pub use opentaskbar_ui::chip_look::{
    awake_side_pad as chip_side_pad, awake_switch_bounds as chip_switch_bounds,
    awake_switch_width as chip_switch_width,
};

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

/// Flyout action IDs.
pub const AWAKE_ACTION_TOGGLE: u32 = 1;
pub const AWAKE_ACTION_SELECT: u32 = 3;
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

/// Owns the dock's OS power request. The session timeline itself is process-wide
/// (shared by every dock runtime), while `SetThreadExecutionState` is thread-affine:
/// each dock UI thread holds and releases only its own request.
#[derive(Debug, Default)]
pub struct AwakeController {
    session: Arc<Mutex<AwakeSession>>,
    request: Option<KeepAwakeRequest>,
    /// Set once the rejected-request warning was logged by this dock.
    warned_rejection: bool,
    /// True in isolated preview runtimes: never calls `SetThreadExecutionState`.
    os_disabled: bool,
}

impl AwakeController {
    /// A controller that renders and drives the given process-wide session.
    pub fn with_shared_session(session: Arc<Mutex<AwakeSession>>) -> Self {
        Self {
            session,
            request: None,
            warned_rejection: false,
            os_disabled: false,
        }
    }

    /// Creates an isolated in-memory controller that updates `session` without
    /// acquiring or releasing Windows `SetThreadExecutionState` power requests.
    pub fn in_memory(session: Arc<Mutex<AwakeSession>>) -> Self {
        Self {
            session,
            request: None,
            warned_rejection: false,
            os_disabled: true,
        }
    }

    fn session(&self) -> std::sync::MutexGuard<'_, AwakeSession> {
        self.session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Applies `keep_display` to this thread's request, acquiring one when needed.
    fn hold_request(&mut self, keep_display: bool) -> bool {
        if self.os_disabled {
            return true;
        }
        let scope = KeepAwakeScope::from_keep_display(keep_display);
        let held = if let Some(request) = self.request.as_mut() {
            request.set_scope(scope)
        } else {
            self.request = KeepAwakeRequest::acquire(scope);
            self.request.is_some()
        };
        if !held && !self.warned_rejection {
            self.warned_rejection = true;
            opentaskbar_core::log::warn("Keep Awake: SetThreadExecutionState was rejected");
        }
        held
    }

    /// Starts a session with `minutes` (`0` = indefinite). If Windows rejects the power
    /// request on this thread and no other dock already holds the session, it stays Off
    /// so the UI never claims a block it does not hold.
    pub fn activate(&mut self, minutes: u32, keep_display: bool, now: Instant) -> bool {
        let held = self.hold_request(keep_display);
        if !held && !self.is_active() {
            return false;
        }
        self.session().start(minutes, now);
        true
    }

    /// Ends the process-wide session and releases this thread's power request.
    pub fn deactivate(&mut self) {
        self.session().stop();
        self.request = None;
    }

    /// Middle-click / primary action: Off starts the default duration, On turns off.
    pub fn toggle(&mut self, settings: &DockSettings, now: Instant) {
        if self.session().is_active() {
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
        let mut session = self.session();
        if session.is_active() {
            session.extend(minutes, now);
            drop(session);
            self.hold_request(keep_display);
        } else {
            drop(session);
            self.activate(minutes, keep_display, now);
        }
    }

    /// Expires a finished timed session and keeps this thread's held scope in line with
    /// the shared session. Returns `true` when the visible state changed.
    pub fn tick(&mut self, settings: &DockSettings, now: Instant) -> bool {
        let mut session = self.session();
        let expired = session.expire_if_due(now);
        let active = session.is_active();
        drop(session);
        if expired {
            self.request = None;
            return true;
        }
        if active {
            // A second dock that did not start the session still holds its own
            // thread-affine request, so the PC stays awake if the starter goes away.
            self.hold_request(settings.awake_keep_display);
        } else if self.request.is_some() {
            self.request = None;
        }
        false
    }

    pub fn is_active(&self) -> bool {
        self.session().is_active()
    }

    #[cfg(test)]
    /// Whether an OS power request is currently held.
    pub fn holds_request(&self) -> bool {
        self.request.is_some()
    }

    pub fn snapshot(&self, settings: &DockSettings, now: Instant) -> AwakeSnapshot {
        let session = self.session();
        AwakeSnapshot {
            mood: session.mood(),
            remaining_secs: session.remaining_secs(now),
            preset_minutes: session.preset_minutes(),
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
        (0, m) => loc::t(loc::Key::AwakeMinutesShort.arg(&m.to_string())),
        (h, 0) => loc::t(loc::Key::AwakeHoursShort.arg(&h.to_string())),
        (h, m) => loc::t(loc::Key::AwakeHoursMinutesShort.args(&[&h.to_string(), &m.to_string()])),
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
        CaffeineMood::Off => loc::t(loc::Key::AwakeStatusSleeping).to_owned(),
        CaffeineMood::ActiveIndefinite => loc::t(loc::Key::AwakeStatusIndefinite).to_owned(),
        CaffeineMood::ActiveTimed => loc::t(
            loc::Key::AwakeStatusActive.arg(&countdown_clock(snapshot.remaining_secs.unwrap_or(0))),
        ),
    }
}

/// Mood accent used for the flyout icon well; AA-legible on both themes.
pub fn mood_accent(mood: CaffeineMood, is_dark: bool) -> Rgb {
    chip_icon_color(mood, is_dark)
}

/// Display and system telemetry tiles: `(label, value)` pairs.
pub fn status_tiles(snapshot: &AwakeSnapshot) -> Vec<(String, String)> {
    let active = snapshot.mood.is_active();
    vec![
        (
            loc::t(loc::Key::AwakeDisplay).to_owned(),
            loc::t(if active && snapshot.keep_display {
                "AwakeDisplayKeptOn"
            } else {
                "AwakeDisplayMayDim"
            })
            .to_owned(),
        ),
        (
            loc::t(loc::Key::AwakeSystemSleep).to_owned(),
            loc::t(if active {
                "AwakeSleepBlocked"
            } else {
                "AwakeSleepNormal"
            })
            .to_owned(),
        ),
        (
            loc::t(loc::Key::AwakeRemaining).to_owned(),
            remaining_label(snapshot)
                .unwrap_or_else(|| loc::t(loc::Key::AwakeRemainingOff).to_owned()),
        ),
        (
            loc::t(loc::Key::AwakeDefaultDuration).to_owned(),
            duration_label(u64::from(snapshot.default_minutes)),
        ),
    ]
}

pub fn build_awake_flyout(snapshot: &AwakeSnapshot, menu_open: bool, is_dark: bool) -> FlyoutSpec {
    use crate::flyout_detail::{gallery, gallery_spec};
    use opentaskbar_ui::flyout::{GalleryItem, GallerySelect, GallerySurface};
    let active = snapshot.mood.is_active();
    // While a session runs its own preset is selected; otherwise the saved default.
    let selected = snapshot.preset_minutes.unwrap_or(snapshot.default_minutes);
    let value = option_label(selected);
    let select = GallerySelect {
        id: AWAKE_ACTION_SELECT,
        value,
        width: 116.0,
        options: AWAKE_DURATION_PRESETS
            .iter()
            .zip(AWAKE_ACTION_PRESET_BASE..)
            .map(|(&minutes, id)| (id, option_label(minutes), minutes == selected))
            .collect(),
        open: menu_open,
    };
    let mut spec = gallery_spec(GallerySurface::Neutral, 360.0);
    spec.blocks.push(gallery(
        GalleryItem::Head {
            glyph: AWAKE_GLYPH,
            tone: crate::flyout_detail::gallery_tones(is_dark).accent,
            title: loc::t(loc::Key::WidgetAwake).to_owned(),
            right: None,
            select: None,
        },
        16.0,
    ));
    if let Some(seconds) = snapshot.remaining_secs.filter(|_| active) {
        spec.blocks.push(FlyoutBlock::Hero {
            value: countdown_clock(seconds),
            caption: None,
            right_meta: None,
            centered: true,
            large: true,
        });
    }
    spec.blocks.push(gallery(
        GalleryItem::SelectRow {
            label: loc::t(loc::Key::AwakeDuration).to_owned(),
            select,
        },
        16.0,
    ));
    spec.blocks.push(gallery(
        GalleryItem::Check {
            id: if snapshot.keep_display {
                AWAKE_ACTION_SYSTEM_ONLY
            } else {
                AWAKE_ACTION_KEEP_DISPLAY
            },
            label: loc::t(loc::Key::AwakeKeepDisplayToo).to_owned(),
            checked: snapshot.keep_display,
        },
        16.0,
    ));
    spec.blocks.push(gallery(
        GalleryItem::Button {
            id: AWAKE_ACTION_TOGGLE,
            label: loc::t(if active { "AwakeStop" } else { "Start" }).to_owned(),
            pressed: active,
        },
        0.0,
    ));
    spec
}

fn option_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 0) => loc::t(loc::Key::AwakeIndefiniteShort).to_owned(),
        (0, m) => loc::t(loc::Key::AwakeOptionMinutes.arg(&m.to_string())),
        (h, 0) => loc::t(loc::Key::AwakeOptionHours.arg(&h.to_string())),
        _ => duration_label(u64::from(minutes)),
    }
}

/// Preset minutes for a flyout preset action ID.
pub fn preset_for_action(id: u32) -> Option<u32> {
    let index = id.checked_sub(AWAKE_ACTION_PRESET_BASE)?;
    AWAKE_DURATION_PRESETS.get(index as usize).copied()
}

#[cfg(test)]
mod tests;
