//! Explicit first-run consent before OpenTaskbar hides the Windows taskbar.
//!
//! A brand-new install asks once with a native Yes/No dialog. Both answers are
//! persisted so the question is never repeated; declining keeps the native
//! taskbar visible and runs the dock alongside it. The decision is frozen for
//! the process lifetime so a dock rebuild can never start (or abandon) a
//! taskbar replacement halfway through a session.
//!
//! The same dialog is the consent point for shell-flyout repositioning: its
//! message explains that Start/Search/Quick Settings surfaces will move next
//! to the dock, and accepting the taskbar replacement also records flyout
//! anchoring as opted-in (`native_flyout_reposition = true`). Declining (or
//! an explicit stored `false`) keeps flyouts in their native positions.
//! Existing users who already stored a flyout preference keep it untouched.

use std::sync::atomic::{AtomicU8, Ordering};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use opentaskbar_shell::taskbar::ReplacementStart;

/// Environment switch for automated and headless runs: the consent dialog is
/// skipped, the Windows taskbar stays visible and nothing is persisted.
pub(crate) const HEADLESS_ENV: &str = "OPENTASKBAR_HEADLESS";

/// What this session does with the Windows taskbar. Consumed by the dock
/// (`begin_replacement`, placement) and the keyboard hook gating (`Win+1..9`
/// dock slot shortcuts). It only ever leaves `Kept` at startup, so a dock
/// rebuild can never begin a replacement the user did not start with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum TaskbarPhase {
    /// The native taskbar stays; the dock runs beside it.
    Kept,
    /// Replacement is wanted but Explorer is not ready; its taskbar still shows.
    Pending,
    /// The native taskbar is hidden for this session.
    Replaced,
}

static PHASE: AtomicU8 = AtomicU8::new(TaskbarPhase::Kept as u8);

/// Publishes `phase` and reports whether it changed.
pub(crate) fn set_phase(phase: TaskbarPhase) -> bool {
    PHASE.swap(phase as u8, Ordering::Relaxed) != phase as u8
}

/// True while the dock has to stay clear of a native taskbar.
pub(crate) fn native_taskbar_stays() -> bool {
    PHASE.load(Ordering::Relaxed) != TaskbarPhase::Replaced as u8
}

/// Outcome of one `begin_replacement` call: the new phase and the retries left.
/// `active` tells whether an earlier start of this session still hides the bar.
/// A start that failed for good leaves the native taskbar in place.
#[must_use]
pub(crate) const fn after_start(
    start: ReplacementStart,
    active: bool,
    retries: u8,
) -> (TaskbarPhase, u8) {
    match (start, active) {
        (ReplacementStart::Started, _) => (TaskbarPhase::Replaced, 0),
        (_, true) => (TaskbarPhase::Replaced, retries),
        (ReplacementStart::ShellPending, false) if retries > 0 => (TaskbarPhase::Pending, retries),
        _ => (TaskbarPhase::Kept, 0),
    }
}

/// Answer to the first-run consent dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConsentAnswer {
    Accepted,
    Declined,
    /// The dialog could not be shown (headless run or `MessageBoxW` failure).
    Unavailable,
}

/// What startup does with a consent answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConsentOutcome {
    /// Whether the updated settings must be written to `settings.json`.
    pub(crate) persist: bool,
    /// Whether this session hides and replaces the Windows taskbar.
    pub(crate) replace_taskbar: bool,
}

/// Maps a `MessageBoxW` result to a consent answer.
#[must_use]
pub(crate) const fn answer_from_message_box(result: i32) -> ConsentAnswer {
    // IDYES = 6, IDNO = 7; 0 means the dialog could not be created.
    match result {
        6 => ConsentAnswer::Accepted,
        7 => ConsentAnswer::Declined,
        _ => ConsentAnswer::Unavailable,
    }
}

/// Applies `answer` to `settings` and reports whether to persist it and
/// whether this session may hide the Windows taskbar. An unavailable answer
/// never hides the taskbar and is not saved, so the next interactive launch
/// still asks.
///
/// Accepting also records the flyout-anchoring opt-in (the dialog text
/// describes it), but only when the user has not stored an explicit flyout
/// preference already, an existing explicit choice always wins.
/// `DockSettings::extra` is a JSON map, so this runs in the non-const path
/// below via a small helper in `resolve_at_startup`.
pub(crate) const fn apply_consent_answer(
    settings: &mut DockSettings,
    answer: ConsentAnswer,
) -> ConsentOutcome {
    match answer {
        ConsentAnswer::Accepted => {
            settings.record_taskbar_replacement_answer(true);
            ConsentOutcome {
                persist: true,
                replace_taskbar: true,
            }
        }
        ConsentAnswer::Declined => {
            settings.record_taskbar_replacement_answer(false);
            ConsentOutcome {
                persist: true,
                replace_taskbar: false,
            }
        }
        ConsentAnswer::Unavailable => ConsentOutcome {
            persist: false,
            replace_taskbar: false,
        },
    }
}

/// True when this session hides and replaces the Windows taskbar.
#[must_use]
pub(crate) fn replacement_enabled() -> bool {
    PHASE.load(Ordering::Relaxed) != TaskbarPhase::Kept as u8
}

/// Keeps the native taskbar for this session without asking or persisting an
/// answer. Used by Safe Mode and `--no-hide-taskbar`; a later normal launch
/// still runs the first-run consent flow when no answer is recorded.
pub(crate) fn keep_native_taskbar() {
    set_phase(TaskbarPhase::Kept);
}

fn headless_requested() -> bool {
    std::env::var_os(HEADLESS_ENV).is_some_and(|value| !value.is_empty() && value != "0")
}

#[cfg(windows)]
fn prompt() -> ConsentAnswer {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };

    let title: Vec<u16> = loc::t(loc::Key::TaskbarReplacementConsentTitle)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let message: Vec<u16> = loc::t(loc::Key::TaskbarReplacementConsentMessage)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: both buffers are null-terminated UTF-16 strings that outlive the
    // modal call; a null owner is valid for a top-level message box.
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    answer_from_message_box(result)
}

/// Records the flyout-anchoring opt-in granted by accepting the consent
/// dialog, unless the user already stored an explicit flyout preference.
fn record_flyout_opt_in(settings: &mut DockSettings) {
    let has_explicit = settings
        .extra
        .get("native_flyout_reposition")
        .or_else(|| settings.extra.get("NativeFlyoutReposition"))
        .is_some_and(serde_json::Value::is_boolean);
    if !has_explicit {
        settings
            .extra
            .insert("native_flyout_reposition".to_owned(), true.into());
    }
}

/// Persists only the consent fields against the latest on-disk settings so a
/// concurrent Settings save made while the modal was open is preserved.
fn persist_consent_answer(
    path: &std::path::Path,
    fallback: &DockSettings,
    answer: ConsentAnswer,
) -> std::io::Result<Option<DockSettings>> {
    opentaskbar_core::settings::update_settings(path, |latest| {
        let mut next = match latest {
            Ok(current) => current,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => fallback.clone(),
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "settings file is unreadable; refusing to overwrite it",
                ));
            }
        };
        if matches!(answer, ConsentAnswer::Accepted) {
            record_flyout_opt_in(&mut next);
        }
        apply_consent_answer(&mut next, answer);
        Ok(Some(next))
    })
}

/// Resolves the session's taskbar-replacement decision before the dock starts,
/// asking the user on a brand-new install. `settings` is updated in place so
/// the dock runs with the recorded answer.
#[cfg(windows)]
pub(crate) fn resolve_at_startup(settings: &mut DockSettings) {
    let replace = if settings.taskbar_replacement_consent_required() {
        let answer = if headless_requested() {
            ConsentAnswer::Unavailable
        } else {
            prompt()
        };
        if matches!(answer, ConsentAnswer::Accepted) {
            record_flyout_opt_in(settings);
        }
        let outcome = apply_consent_answer(settings, answer);
        opentaskbar_core::log::info(format!(
            "Taskbar replacement consent: {answer:?} (replace={}).",
            outcome.replace_taskbar
        ));
        if outcome.persist {
            let path = opentaskbar_core::paths::settings_path();
            match persist_consent_answer(&path, settings, answer) {
                Ok(Some(persisted)) => *settings = persisted,
                Ok(None) => {}
                Err(error) => {
                    opentaskbar_core::log::warn(format!(
                        "Could not save the taskbar replacement answer: {error}"
                    ));
                }
            }
        }
        outcome.replace_taskbar
    } else {
        settings.replace_windows_taskbar && !headless_requested()
    };
    // Placed as if the taskbar were gone already: the dock appears first and the
    // taskbar goes a moment later, so the dock does not jump on every start.
    set_phase(if replace {
        TaskbarPhase::Replaced
    } else {
        TaskbarPhase::Kept
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_keeps_the_native_taskbar() {
        use ReplacementStart::{ShellPending, Started, Unavailable};
        use TaskbarPhase::{Kept, Pending, Replaced};
        assert_eq!(after_start(Started, true, 10), (Replaced, 0));
        assert_eq!(after_start(ShellPending, false, 10), (Pending, 10));
        assert_eq!(after_start(ShellPending, false, 0), (Kept, 0));
        // No watchdog, no journal: nothing was hidden and nothing is retried.
        assert_eq!(after_start(Unavailable, false, 10), (Kept, 0));
        // A rebuild that meets a busy shell keeps the bar hidden and tries again.
        assert_eq!(after_start(Unavailable, true, 10), (Replaced, 10));
    }

    #[test]
    fn message_box_results_map_to_answers() {
        assert_eq!(answer_from_message_box(6), ConsentAnswer::Accepted);
        assert_eq!(answer_from_message_box(7), ConsentAnswer::Declined);
        assert_eq!(answer_from_message_box(0), ConsentAnswer::Unavailable);
        assert_eq!(answer_from_message_box(2), ConsentAnswer::Unavailable);
    }

    #[test]
    fn accepting_persists_consent_and_replaces_the_taskbar() {
        let mut settings = DockSettings::default();
        let outcome = apply_consent_answer(&mut settings, ConsentAnswer::Accepted);
        assert_eq!(
            outcome,
            ConsentOutcome {
                persist: true,
                replace_taskbar: true
            }
        );
        assert!(settings.taskbar_replacement_consented);
        assert!(settings.replace_windows_taskbar);
        assert!(!settings.taskbar_replacement_consent_required());
    }

    #[test]
    fn declining_persists_the_answer_and_keeps_the_native_taskbar() {
        let mut settings = DockSettings::default();
        let outcome = apply_consent_answer(&mut settings, ConsentAnswer::Declined);
        assert_eq!(
            outcome,
            ConsentOutcome {
                persist: true,
                replace_taskbar: false
            }
        );
        assert!(settings.taskbar_replacement_consented);
        assert!(!settings.replace_windows_taskbar);
        assert!(!settings.taskbar_replacement_consent_required());
    }

    #[test]
    fn unavailable_dialog_never_hides_the_taskbar_and_asks_again_later() {
        let mut settings = DockSettings::default();
        let outcome = apply_consent_answer(&mut settings, ConsentAnswer::Unavailable);
        assert_eq!(
            outcome,
            ConsentOutcome {
                persist: false,
                replace_taskbar: false
            }
        );
        assert!(settings.taskbar_replacement_consent_required());
    }

    #[test]
    fn persist_consent_answer_preserves_concurrent_settings_edits() {
        let dir =
            std::env::temp_dir().join(format!("opentaskbar-consent-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");

        // Startup read an older snapshot before Settings saved a newer edit.
        let mut stale_startup = DockSettings::default();
        let mut concurrent = DockSettings {
            weather_city: "Izmir".to_owned(),
            ..DockSettings::default()
        };
        concurrent
            .extra
            .insert("native_flyout_reposition".to_owned(), false.into());
        opentaskbar_core::settings::write_settings_to(&path, &concurrent).unwrap();

        apply_consent_answer(&mut stale_startup, ConsentAnswer::Accepted);
        let saved = persist_consent_answer(&path, &stale_startup, ConsentAnswer::Accepted)
            .unwrap()
            .expect("settings written");
        assert_eq!(saved.weather_city, "Izmir");
        assert_eq!(
            saved.extra.get("native_flyout_reposition"),
            Some(&serde_json::Value::Bool(false))
        );
        assert!(saved.taskbar_replacement_consented);
        assert!(saved.replace_windows_taskbar);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
