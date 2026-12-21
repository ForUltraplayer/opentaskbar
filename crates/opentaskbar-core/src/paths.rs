//! Single source of truth for the files shared by the reference and Rust builds.
//!
//! Both builds write under `%LOCALAPPDATA%\OpenTaskbar`, including the same `log.txt`
//! name. Users and support instructions therefore only ever see one diagnostics path.

use std::path::{Path, PathBuf};

/// Folder name used by the reference build since v0.1.
pub const APP_DATA_FOLDER_NAME: &str = "OpenTaskbar";
pub const SETTINGS_FILE_NAME: &str = "settings.json";
pub const LOCAL_WIDGET_DATA_FILE_NAME: &str = "widget-data.json";
pub const SCREEN_TIME_FILE_NAME: &str = "screen-time.json";
pub const WIRELESS_BATTERY_HISTORY_FILE_NAME: &str = "wireless-battery-history.json";
/// Shared diagnostics file. The Rust build intentionally uses the same `log.txt` name as the
/// original build so there is no second, unfamiliar log file for users or support to find.
pub const RUST_LOG_FILE_NAME: &str = "log.txt";
/// Historic alias kept for callers and log rotation; it matches `RUST_LOG_FILE_NAME`.
/// `log::init` honors its argument.
pub const LEGACY_RUST_LOG_FILE_NAME: &str = RUST_LOG_FILE_NAME;
pub const THEMES_FOLDER_NAME: &str = "Themes";
pub const SECRETS_FOLDER_NAME: &str = "secrets";
pub const WATCHDOG_FILE_NAME: &str = "OpenTaskbarWatchdog.exe";
pub const RENDER_MODE_FILE_NAME: &str = "render-mode.json";
pub const RUST_CACHE_DIR: &str = "rust-cache/icon-cache";

fn from_base(base: &Path) -> PathBuf {
    base.join(APP_DATA_FOLDER_NAME)
}

/// `%LOCALAPPDATA%\OpenTaskbar`; falls back to `%TEMP%\OpenTaskbar` when the
/// environment variable is absent (e.g. tests or a stripped-down service host).
pub fn shared_app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    from_base(&base)
}

pub fn settings_path() -> PathBuf {
    shared_app_data_dir().join(SETTINGS_FILE_NAME)
}

pub fn local_widget_data_path() -> PathBuf {
    shared_app_data_dir().join(LOCAL_WIDGET_DATA_FILE_NAME)
}

pub fn screen_time_path() -> PathBuf {
    shared_app_data_dir().join(SCREEN_TIME_FILE_NAME)
}

pub fn wireless_battery_history_path() -> PathBuf {
    shared_app_data_dir().join(WIRELESS_BATTERY_HISTORY_FILE_NAME)
}

pub fn rust_log_path() -> PathBuf {
    shared_app_data_dir().join(RUST_LOG_FILE_NAME)
}

pub fn theme_root() -> PathBuf {
    shared_app_data_dir().join(THEMES_FOLDER_NAME)
}

pub fn secrets_dir() -> PathBuf {
    shared_app_data_dir().join(SECRETS_FOLDER_NAME)
}

pub fn watchdog_path() -> PathBuf {
    shared_app_data_dir().join(WATCHDOG_FILE_NAME)
}

pub fn render_mode_path() -> PathBuf {
    shared_app_data_dir().join(RENDER_MODE_FILE_NAME)
}

pub fn rust_cache_dir() -> PathBuf {
    shared_app_data_dir().join(RUST_CACHE_DIR)
}

/// Journal files (`taskbar-state.txt`, `flyout-positions.txt`, ...) live in the
/// same root as the reference build so the native watchdog can read them unchanged.
pub fn journal_path(name: &str) -> PathBuf {
    shared_app_data_dir().join(name)
}

#[cfg(test)]
#[path = "../tests/unit/paths_tests.rs"]
mod tests;
