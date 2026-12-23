//! Focus / Break session engine — `FocusWidget.cs` parity.
//!
//! Adds the Break phase, Asterisk chime, session numbering and the
//! `FocusMinutes` / `FocusBreakMinutes` / `FocusSessions` settings. `SharedFocusSession` lets the
//! dock chip, flyout and island render the same state without duplicated timers.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::needless_continue, clippy::redundant_closure_for_method_calls)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use opentaskbar_ui::flyout::FlyoutButton;
use opentaskbar_ui::flyout::{FlyoutBlock, FlyoutSpec};
use std::borrow::Cow;

pub const FOCUS_TAB_FOCUS_ID: u32 = 10;
pub const FOCUS_TAB_SHORT_BREAK_ID: u32 = 11;
pub const FOCUS_TAB_LONG_BREAK_ID: u32 = 12;
pub const FOCUS_DURATION_INPUT_ID: u32 = 50;

/// `FocusWidget.Phase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusPhase {
    Focus,
    Break,
}

impl FocusPhase {
    pub fn label(self) -> String {
        match self {
            Self::Focus => loc::t(loc::Key::Focus).to_owned(),
            Self::Break => loc::t(loc::Key::Break).to_owned(),
        }
    }
}

/// Emitted by `tick` so the caller can play the chime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusEvent {
    None,
    /// A phase finished and the caller should play the break chime.
    PhaseEnded(FocusPhase),
    /// A full focus+break cycle completed (session counter incremented).
    CycleCompleted,
}

/// Shared focus and break session state.
#[derive(Clone, Debug)]
pub struct FocusSession {
    pub phase: FocusPhase,
    pub running: bool,
    pub remaining_secs: u64,
    pub focus_minutes: u64,
    pub break_minutes: u64,
    pub long_break_minutes: u64,
    pub is_long_break: bool,
    pub sessions_target: u64,
    pub sessions_completed: u64,
    pub focus_minutes_total: u64,
    /// Number of the currently running/next session (1-based), matching reference UI.
    pub session_number: u64,
    /// Unvalidated text draft when typing into the duration box.
    pub duration_draft: Option<String>,
    /// True when the user entered an invalid duration outside `1..=1440`.
    pub duration_invalid: bool,
}

impl Default for FocusSession {
    fn default() -> Self {
        Self {
            phase: FocusPhase::Focus,
            running: false,
            remaining_secs: 25 * 60,
            focus_minutes: 25,
            break_minutes: 5,
            long_break_minutes: 15,
            is_long_break: false,
            sessions_target: 4,
            sessions_completed: 0,
            focus_minutes_total: 0,
            session_number: 1,
            duration_draft: None,
            duration_invalid: false,
        }
    }
}

impl FocusSession {
    /// Reads `FocusMinutes`, `FocusBreakMinutes`, `FocusSessions` from settings without
    /// serializing the full `DockSettings` struct on the UI hot path.
    pub fn from_settings(settings: &DockSettings) -> Self {
        let extra_i64 = |key: &str| -> Option<i64> {
            settings
                .extra
                .get(key)
                .and_then(|v| v.as_i64())
                .or_else(|| {
                    settings
                        .extra
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(key))
                        .and_then(|(_, v)| v.as_i64())
                })
        };
        let focus = extra_i64("FocusMinutes")
            .unwrap_or_else(|| i64::from(settings.focus_minutes))
            .clamp(1, 180) as u64;
        let break_mins = extra_i64("FocusBreakMinutes")
            .unwrap_or_else(|| i64::from(settings.focus_break_minutes))
            .clamp(0, 60) as u64;
        let target = extra_i64("FocusSessions")
            .or_else(|| {
                (settings.focus_sessions == 4)
                    .then(|| extra_i64("FocusBreakSessions"))
                    .flatten()
            })
            .unwrap_or_else(|| i64::from(settings.focus_sessions))
            .clamp(1, 20) as u64;
        Self {
            remaining_secs: focus * 60,
            focus_minutes: focus,
            break_minutes: break_mins,
            sessions_target: target,
            ..Self::default()
        }
    }

    /// Synchronizes duration & target settings into this session whenever it is idle so
    /// edits made in Settings take effect immediately without clobbering an active timer.
    pub fn sync_from_settings(&mut self, settings: &DockSettings) {
        if self.running {
            return;
        }
        let fresh = Self::from_settings(settings);
        let at_start = self.phase == FocusPhase::Focus
            && self.remaining_secs == self.focus_minutes.saturating_mul(60);
        let break_at_start = self.phase == FocusPhase::Break
            && self.remaining_secs == self.break_minutes.saturating_mul(60);
        self.focus_minutes = fresh.focus_minutes;
        self.break_minutes = fresh.break_minutes;
        self.sessions_target = fresh.sessions_target;
        if at_start {
            self.remaining_secs = self.focus_minutes.saturating_mul(60);
        } else if break_at_start {
            self.remaining_secs = self.break_minutes.saturating_mul(60);
        }
        self.session_number = (self.sessions_completed % self.sessions_target.max(1)) + 1;
    }

    pub fn mode_index(&self) -> usize {
        match self.phase {
            FocusPhase::Focus => 0,
            FocusPhase::Break if self.is_long_break => 2,
            FocusPhase::Break => 1,
        }
    }

    pub fn active_mode_minutes(&self) -> u64 {
        match self.phase {
            FocusPhase::Focus => self.focus_minutes,
            FocusPhase::Break if self.is_long_break => self.long_break_minutes,
            FocusPhase::Break => self.break_minutes,
        }
    }

    pub fn select_mode(&mut self, mode: usize) {
        self.running = false;
        self.duration_draft = None;
        self.duration_invalid = false;
        match mode {
            1 => {
                self.phase = FocusPhase::Break;
                self.is_long_break = false;
                self.remaining_secs = self.break_minutes.max(1).saturating_mul(60);
            }
            2 => {
                self.phase = FocusPhase::Break;
                self.is_long_break = true;
                self.remaining_secs = self.long_break_minutes.max(1).saturating_mul(60);
            }
            _ => {
                self.phase = FocusPhase::Focus;
                self.is_long_break = false;
                self.remaining_secs = self.focus_minutes.max(1).saturating_mul(60);
            }
        }
        self.session_number = (self.sessions_completed % self.sessions_target.max(1)) + 1;
    }

    pub fn reset_current_mode(&mut self) {
        let mode = self.mode_index();
        self.select_mode(mode);
    }

    pub fn apply_duration_input(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if let Ok(mins) = trimmed.parse::<u64>()
            && (1..=1440).contains(&mins)
        {
            match self.mode_index() {
                1 => self.break_minutes = mins,
                2 => self.long_break_minutes = mins,
                _ => self.focus_minutes = mins,
            }
            self.running = false;
            self.remaining_secs = mins.saturating_mul(60);
            self.duration_draft = None;
            self.duration_invalid = false;
        } else {
            self.duration_draft = Some(raw.to_owned());
            self.duration_invalid = true;
        }
    }

    pub fn phase_duration_secs(&self) -> u64 {
        match self.phase {
            FocusPhase::Focus => self.focus_minutes.saturating_mul(60),
            FocusPhase::Break if self.is_long_break => self.long_break_minutes.saturating_mul(60),
            FocusPhase::Break => self.break_minutes.saturating_mul(60),
        }
        .max(1)
    }

    /// Finished sessions of the current round and its length. The round stays complete
    /// during the long break that follows it.
    #[must_use]
    pub fn round_progress(&self) -> (u8, u8) {
        let target = self.sessions_target.clamp(1, 8);
        let done = self.sessions_completed % target;
        let finished = self.mode_index() == 2 && self.sessions_completed > 0 && done == 0;
        (if finished { target } else { done } as u8, target as u8)
    }

    pub fn progress_ratio(&self) -> f32 {
        (self.remaining_secs as f32 / self.phase_duration_secs() as f32).clamp(0.0, 1.0)
    }

    /// Advances by `secs`; may cross one or more phase boundaries. Leftover time is carried
    /// into the next phase instead of being discarded, so a long stall still advances the
    /// session correctly. Returns the first meaningful event (a `PhaseEnded` chime is never
    /// overwritten by a later `CycleCompleted`) so the UI reacts once per frame.
    pub fn tick(&mut self, secs: u64) -> FocusEvent {
        if !self.running || secs == 0 {
            return FocusEvent::None;
        }
        let mut left = secs;
        let mut event = FocusEvent::None;
        while left > 0 {
            let consumed = self.remaining_secs.min(left);
            self.remaining_secs = self.remaining_secs.saturating_sub(consumed);
            left -= consumed;
            if self.remaining_secs > 0 {
                break;
            }
            match self.phase {
                FocusPhase::Focus => {
                    self.focus_minutes_total =
                        self.focus_minutes_total.saturating_add(self.focus_minutes);
                    self.sessions_completed = self.sessions_completed.saturating_add(1);
                    let target = self.sessions_target.max(1);
                    let long_break =
                        self.break_minutes > 0 && self.sessions_completed.is_multiple_of(target);
                    self.phase = FocusPhase::Break;
                    self.is_long_break = long_break;
                    self.remaining_secs = if long_break {
                        self.long_break_minutes.saturating_mul(60)
                    } else {
                        self.break_minutes.saturating_mul(60)
                    };
                    if event == FocusEvent::None {
                        event = FocusEvent::PhaseEnded(FocusPhase::Focus);
                    }
                    if self.remaining_secs == 0 {
                        // Zero-length break: carry the overflow straight into the next focus phase.
                        continue;
                    }
                }
                FocusPhase::Break => {
                    self.phase = FocusPhase::Focus;
                    self.is_long_break = false;
                    self.remaining_secs = self.focus_minutes.saturating_mul(60);
                    self.session_number =
                        (self.sessions_completed % self.sessions_target.max(1)) + 1;
                    if event == FocusEvent::None {
                        event = FocusEvent::CycleCompleted;
                    }
                }
            }
        }
        event
    }

    pub fn toggle(&mut self) {
        if !self.running && self.remaining_secs == 0 {
            self.remaining_secs = self.phase_duration_secs();
        }
        self.running = !self.running;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.phase = FocusPhase::Focus;
        self.is_long_break = false;
        self.duration_draft = None;
        self.duration_invalid = false;
        self.remaining_secs = self.focus_minutes.saturating_mul(60);
        self.session_number = (self.sessions_completed % self.sessions_target.max(1)) + 1;
    }

    pub fn set_focus_minutes(&mut self, mins: u64) {
        self.focus_minutes = mins.clamp(1, 180);
        if self.phase == FocusPhase::Focus {
            self.remaining_secs = self.focus_minutes * 60;
            self.running = false;
        }
    }

    pub fn skip_phase(&mut self) {
        let was_running = self.running;
        self.running = true;
        let _ = self.tick(self.remaining_secs.max(1));
        self.running = was_running;
    }

    pub fn session_label(&self) -> String {
        loc::t(loc::Key::FocusSessionProgress.args(&[
            &self.session_number.to_string(),
            &self.sessions_target.to_string(),
        ]))
    }

    pub fn status_text(&self) -> String {
        format!("{} · {}", self.phase.label(), self.session_label())
    }
}

/// Shared handle used by the dock chip, widget flyout and dynamic island.
#[derive(Clone)]
pub struct SharedFocusSession(Arc<FocusShared>);

#[derive(Default)]
struct FocusShared {
    session: Mutex<FocusSession>,
    /// Set when one handle is shared by several docks: the session is then
    /// advanced by the wall clock exactly once instead of once per dock tick.
    process_shared: AtomicBool,
    /// Reference point of the last wall-clock advance.
    advance: Mutex<FocusAdvance>,
}

#[derive(Default)]
struct FocusAdvance {
    at: Option<Instant>,
    running: bool,
}

impl Default for SharedFocusSession {
    fn default() -> Self {
        Self(Arc::new(FocusShared::default()))
    }
}

impl SharedFocusSession {
    pub fn new(session: FocusSession) -> Self {
        Self(Arc::new(FocusShared {
            session: Mutex::new(session),
            ..FocusShared::default()
        }))
    }

    pub fn with<R>(&self, f: impl FnOnce(&FocusSession) -> R) -> Option<R> {
        self.0.session.lock().ok().map(|g| f(&g))
    }

    pub fn with_mut<R>(&self, f: impl FnOnce(&mut FocusSession) -> R) -> Option<R> {
        self.0.session.lock().ok().map(|mut g| f(&mut g))
    }

    pub fn snapshot(&self) -> FocusSession {
        self.with(Clone::clone).unwrap_or_default()
    }

    /// Marks the handle as shared between docks (see [`Self::advance`]).
    pub fn mark_process_shared(&self) {
        self.0.process_shared.store(true, Ordering::Relaxed);
    }

    /// Advances a running session. A private handle consumes exactly `secs`
    /// (tests and previews drive it deterministically); a process-shared handle
    /// consumes each wall-clock slice once, so two docks cannot run it twice as
    /// fast. The caller's `secs` is still used for the first tick after a
    /// start/resume, so no time is lost at the transition.
    pub fn advance(&self, secs: u64, now: Instant) -> FocusEvent {
        if !self.0.process_shared.load(Ordering::Relaxed) {
            return self
                .with_mut(|s| crate::island::advance_focus(s, secs))
                .unwrap_or(FocusEvent::None);
        }
        let running = self.with(|s| s.running).unwrap_or(false);
        let mut clock = self
            .0
            .advance
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !running {
            clock.running = false;
            clock.at = Some(now);
            return FocusEvent::None;
        }
        if !clock.running {
            clock.running = true;
            clock.at = Some(now.checked_sub(Duration::from_secs(secs)).unwrap_or(now));
        }
        let at = clock.at.unwrap_or(now);
        let whole = now.saturating_duration_since(at).as_secs();
        if whole > 0 {
            clock.at = Some(at + Duration::from_secs(whole));
        }
        drop(clock);
        if whole == 0 {
            return FocusEvent::None;
        }
        self.with_mut(|s| crate::island::advance_focus(s, whole))
            .unwrap_or(FocusEvent::None)
    }
}

/// `SystemSounds.Asterisk.Play()` → native Win32 `MessageBeep(MB_ICONASTERISK)`.
pub fn play_break_chime() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBeep(u_type: u32) -> i32;
        }
        // SAFETY: `MessageBeep(MB_ICONASTERISK)` is a stateless Win32 sound call.
        unsafe {
            let _ = MessageBeep(0x0000_0040);
        }
    }
}

/// Builds the redesigned live Pomodoro flyout matching `#pomodoro` in the design gallery.
pub fn build_focus_flyout(session: &FocusSession, is_dark: bool) -> FlyoutSpec {
    let mode = session.mode_index();
    let is_break = mode != 0;
    let target = session.sessions_target.clamp(1, 8);
    let done = (session.sessions_completed % target) as usize;
    let tones = crate::flyout_detail::gallery_tones(is_dark);
    let focus_accent = if is_break { tones.mint } else { tones.red };
    let caption = match mode {
        0 => loc::t(
            loc::Key::FocusRoundProgress.args(&[&(done + 1).to_string(), &target.to_string()]),
        ),
        1 => loc::t(loc::Key::FocusShortBreak).to_owned(),
        _ => loc::t(loc::Key::FocusLongBreak).to_owned(),
    };
    let stage_completed = usize::from(session.round_progress().0);
    let active_fraction = if mode == 0 {
        Some((1.0 - session.progress_ratio()).clamp(0.0, 1.0))
    } else {
        None
    };
    let full_secs = session.phase_duration_secs();
    let start_label = if session.running {
        loc::t(loc::Key::TimedWidgetPause)
    } else if session.remaining_secs < full_secs && session.remaining_secs > 0 {
        loc::t(loc::Key::TimedWidgetResume)
    } else {
        loc::t(loc::Key::TimedWidgetStart)
    };
    let duration_val = session
        .duration_draft
        .clone()
        .unwrap_or_else(|| session.active_mode_minutes().to_string());

    let mut blocks = vec![
        FlyoutBlock::HeaderBar {
            glyph: 0xE823,
            glyph_color: tones.amber,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetFocus)),
            right_text: None,
            right_text_color: None,
            action_id: None,
            action_glyph: None,
        },
        FlyoutBlock::SegmentedTabs {
            items: vec![
                (
                    FOCUS_TAB_FOCUS_ID,
                    loc::t(loc::Key::Focus).to_owned(),
                    mode == 0,
                ),
                (
                    FOCUS_TAB_SHORT_BREAK_ID,
                    loc::t(loc::Key::FocusShortBreak).to_owned(),
                    mode == 1,
                ),
                (
                    FOCUS_TAB_LONG_BREAK_ID,
                    loc::t(loc::Key::FocusLongBreak).to_owned(),
                    mode == 2,
                ),
            ],
            disabled: session.running,
        },
        FlyoutBlock::PomodoroHero {
            time_text: format_mm_secs(session.remaining_secs),
            caption,
            accent: focus_accent,
        },
        FlyoutBlock::StageProgress {
            completed: stage_completed,
            total: target as usize,
            active_fraction,
            accent: focus_accent,
        },
        FlyoutBlock::InlineNumberInput {
            id: FOCUS_DURATION_INPUT_ID,
            label: loc::t(loc::Key::TimerDurationMinutes).to_owned(),
            value: duration_val,
            min: 1.0,
            max: 1440.0,
            disabled: session.running,
        },
        FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(1, start_label, true)
                .with_accent(focus_accent)
                .with_disabled(session.duration_invalid),
            FlyoutButton::new(2, loc::t(loc::Key::Reset), false),
        ]),
    ];
    if session.duration_invalid {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::TimerDurationInvalid,
        ))));
    }

    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 360.0,
        blocks,
    }
}

/// Single source for the `mm:ss` / `hh:mm:ss` countdown display used by runtime chips,
/// tooltips and the focus flyout.
pub fn format_mm_secs(total: u64) -> String {
    if total >= 3600 {
        format!(
            "{:02}:{:02}:{:02}",
            total / 3600,
            (total % 3600) / 60,
            total % 60
        )
    } else {
        format!("{:02}:{:02}", total / 60, total % 60)
    }
}

#[cfg(test)]
mod tests;
