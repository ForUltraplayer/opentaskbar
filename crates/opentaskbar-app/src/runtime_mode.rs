//! Process-lifetime feature gates for Safe Mode and the individual
//! `--disable-hooks` / `--disable-widgets` / `--no-hide-taskbar` overrides.
//!
//! The settings snapshot is re-read from disk when the dock reloads, so
//! overrides must be re-applied after every reload. These gates are set once at
//! startup and only ever narrow capabilities; they are not a mutable policy.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use opentaskbar_core::settings::DockSettings;

use crate::startup_options::LaunchOptions;

static HOOKS_ENABLED: AtomicBool = AtomicBool::new(true);
static WIDGETS_ENABLED: AtomicBool = AtomicBool::new(true);
static OVERRIDES: OnceLock<LaunchOptions> = OnceLock::new();

/// Installs the session policy. Later calls are ignored: the first launch's
/// flags own the process lifetime.
pub(crate) fn install(launch: &LaunchOptions) {
    HOOKS_ENABLED.store(launch.hooks_enabled(), Ordering::SeqCst);
    WIDGETS_ENABLED.store(launch.widgets_enabled(), Ordering::SeqCst);
    let _ = OVERRIDES.set(launch.clone());
}

pub(crate) fn hooks_enabled() -> bool {
    HOOKS_ENABLED.load(Ordering::SeqCst)
}

pub(crate) fn widgets_enabled() -> bool {
    WIDGETS_ENABLED.load(Ordering::SeqCst)
}

/// Re-applies the session overrides after a settings reload. No-op before
/// `install` (tests and short-lived helper modes keep their caller's settings).
pub(crate) fn apply_overrides(settings: &mut DockSettings) {
    if let Some(launch) = OVERRIDES.get() {
        launch.apply_to_settings(settings);
    }
}
