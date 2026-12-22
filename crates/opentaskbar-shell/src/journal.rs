//! Recovery journal recording Explorer's taskbar state before hiding it.
//! Uses `%LOCALAPPDATA%\OpenTaskbar\taskbar-state.txt` so the native C
//! `OpenTaskbarWatchdog.exe` reads the exact same file on crash/kill recovery.
//!
//! Wire format is `TaskbarReplacementSession.WriteJournal` parity: a single
//! decimal number with **no trailing newline**, containing only the two
//! supported AppBar state bits (`ABS_AUTOHIDE | ABS_ALWAYSONTOP`).
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// `ABS_AUTOHIDE | ABS_ALWAYSONTOP` — `SupportedTaskbarState`.
pub const SUPPORTED_STATE_MASK: u32 = 0x03;
/// A missing/damaged journal must restore a *visible* taskbar, never a guessed hidden state.
pub const DEFAULT_STATE: u32 = 0;

fn journal_path() -> PathBuf {
    opentaskbar_core::paths::journal_path("taskbar-state.txt")
}

fn content_path() -> PathBuf {
    opentaskbar_core::paths::journal_path("taskbar-content.txt")
}

/// The bits record which primary taskbar children were visible at takeover.
pub fn read_content() -> Option<u32> {
    let value = read_value_from(&content_path())?;
    (value <= 15).then_some(value)
}

pub fn write_content(content: u32) -> std::io::Result<()> {
    write_value_to(&content_path(), content & 15)
}

pub fn has_pending() -> bool {
    journal_path().exists()
}

/// Parses the reference wire form. Anything outside the two supported bits is invalid,
/// exactly like `TaskbarReplacementSession.ParseJournal` (`state & ~0x03 != 0`).
#[must_use]
pub fn parse_state(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let state = text.parse::<u32>().ok()?;
    (state & !SUPPORTED_STATE_MASK == 0).then_some(state)
}

static JOURNAL_TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Unique temp path for one journal write. A fixed `.tmp` name let two
/// racing writers (this process's threads, or a second process) clobber
/// each other's temp file and delete the winner's journal via the
/// remove-then-rename fallback below.
fn unique_tmp_path(path: &Path) -> PathBuf {
    let sequence = JOURNAL_TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut file_name = path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_default();
    file_name.push(format!(".tmp-{}-{sequence}", std::process::id()));
    path.with_file_name(file_name)
}

fn write_state_to(path: &Path, state: u32) -> std::io::Result<()> {
    write_value_to(path, state & SUPPORTED_STATE_MASK)
}

fn write_value_to(path: &Path, value: u32) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = unique_tmp_path(path);
    // No trailing newline: `File.WriteAllText(state.ToString(InvariantCulture))`.
    fs::write(&tmp, value.to_string())?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() && fs::remove_file(path).is_ok() => fs::rename(&tmp, path),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

pub fn write_state(state: u32) -> std::io::Result<()> {
    let path = journal_path();
    let result = write_state_to(&path, state);
    if let Err(ref err) = result {
        opentaskbar_core::log::warn(format!(
            "Taskbar journal write failed at {}: {err}; crash recovery may be degraded",
            path.display()
        ));
    }
    result
}

fn read_state_from(path: &Path) -> Option<u32> {
    read_value_from(path).filter(|state| state & !SUPPORTED_STATE_MASK == 0)
}

fn read_value_from(path: &Path) -> Option<u32> {
    // The whole journal is one decimal state; read through a hard cap so a
    // same-user process cannot turn startup recovery into an unbounded
    // allocation. One byte over the cap is enough to reject the file.
    const MAX_JOURNAL_BYTES: u64 = 64;
    let file = fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_JOURNAL_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_JOURNAL_BYTES {
        return None;
    }
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

pub fn read_state() -> Option<u32> {
    read_state_from(&journal_path())
}

/// Explicit name used by cross-workstream callers. Invalid states are rejected
/// rather than silently propagated to the watchdog.
pub fn read_state_valid() -> Option<u32> {
    read_state()
}

/// `ForceRestore` stale-journal rule: when the taskbar is already visible
/// with a *different* state, the journal belongs to a previous session and
/// must be ignored instead of overwriting the user's current state.
#[must_use]
pub const fn resolve_state(journal_state: u32, taskbar_visible: bool, current_state: u32) -> u32 {
    if taskbar_visible && (current_state & SUPPORTED_STATE_MASK) != journal_state {
        current_state & SUPPORTED_STATE_MASK
    } else {
        journal_state & SUPPORTED_STATE_MASK
    }
}

/// Reads the journal and applies validation + stale detection in one step.
#[must_use]
pub fn effective_state(current_state: u32, taskbar_visible: bool) -> u32 {
    match read_state_valid() {
        Some(state) => resolve_state(state, taskbar_visible, current_state),
        // Invalid journal → 0 when hidden (visible taskbar is safe); when the
        // taskbar is visible, keep the live state instead of hiding it.
        None if taskbar_visible => current_state & SUPPORTED_STATE_MASK,
        None => DEFAULT_STATE,
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn clear() -> std::io::Result<()> {
    // Keep the content record if removing the state record failed.
    remove_if_present(&journal_path())?;
    remove_if_present(&content_path())
}

#[cfg(test)]
#[path = "../tests/unit/journal_tests.rs"]
mod tests;
