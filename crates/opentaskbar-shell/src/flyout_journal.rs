//! Reference-compatible shell flyout journal helpers.
//!
//! Mirrors `ShellFlyoutPositionJournal.cs` / `ShellFlyoutPositionRegistry.cs`.
//! The live writer/reader used by the dock lives in `flyout_writer`; this module
//! owns the shared wire-format parser, the dock-flyout tag journal and the
//! optional generation/seq intent records. A normal exit clears the journal
//! after verification; a hard kill leaves it for the native watchdog.
//!
//! The file is `%LOCALAPPDATA%\OpenTaskbar\flyout-positions.txt`, with
//! `handle pid left top` per line (optionally followed by `generation=N seq=M`).
//! Writes always target a `*.tmp` file and are atomically renamed, so a killed
//! process cannot leave a half-written journal behind.
//!
//! The core is pure std. `read_valid()` / `is_current()` additionally verify on
//! Windows that a recycled HWND still belongs to the recorded PID.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

/// Original position recorded for a flyout and the PID that owned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyoutPosition {
    pub handle: usize,
    pub pid: u32,
    pub left: i32,
    pub top: i32,
}

/// `ShellFlyoutPositionRegistry.Generation` and the per-record sequence.
/// The native watchdog only consumes the first four fields of a position line,
/// so these tokens are appended by the opt-in `write_all_to_with_meta` writer;
/// the reader accepts both the legacy four-field form and the extended one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JournalMeta {
    pub generation: u64,
    pub seq: u64,
}

/// The reference flyout kinds whose intent journal carries `generation`/`seq` tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyoutKind {
    Start,
    Search,
    ControlCenter,
}

impl FlyoutKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "START",
            Self::Search => "SEARCH",
            Self::ControlCenter => "CONTROL_CENTER",
        }
    }
}

/// One `START generation=42 seq=7` style journal line (reference parity).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyoutKindRecord {
    pub kind: FlyoutKind,
    pub generation: u32,
    pub seq: u32,
}

impl FlyoutKindRecord {
    /// Serializes the reference wire form, e.g. `CONTROL_CENTER generation=9 seq=3`.
    pub fn to_line(self) -> String {
        format!(
            "{} generation={} seq={}",
            self.kind.as_str(),
            self.generation,
            self.seq
        )
    }

    /// Parses the reference wire form. Unknown keys, missing fields and extra tokens
    /// are rejected so a truncated journal line never restores stale metadata.
    #[must_use]
    pub fn from_line(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        let kind = match words.next()? {
            "START" => FlyoutKind::Start,
            "SEARCH" => FlyoutKind::Search,
            "CONTROL_CENTER" => FlyoutKind::ControlCenter,
            _ => return None,
        };
        let (mut generation, mut seq) = (None, None);
        for word in words {
            let (key, value) = word.split_once('=')?;
            let number = parse_unsigned(value)?;
            match key {
                "generation" => generation = Some(number),
                "seq" => seq = Some(number),
                _ => return None,
            }
        }
        Some(Self {
            kind,
            generation: generation?,
            seq: seq?,
        })
    }
}

const MAX_ENTRIES: usize = 16;

/// Tag-keyed positions for our own flyouts (dock flyouts are not shell flyouts, so the
/// HWND/PID journal above cannot describe them). Stored next to the reference-compatible journal.
fn tag_journal_path() -> PathBuf {
    journal_path().with_file_name("dock-flyout-positions.txt")
}

/// Remembers the last position of a dock flyout (`tray`, `clock`, `audio`, ...).
pub fn write_tag(tag: &str, left: i32, top: i32) {
    if tag.is_empty() || tag.contains(|c: char| c.is_whitespace()) {
        return;
    }
    let path = tag_journal_path();
    let mut entries: Vec<(String, i32, i32)> = read_tags_inner(&path);
    if let Some(entry) = entries.iter_mut().find(|(name, _, _)| name == tag) {
        entry.1 = left;
        entry.2 = top;
    } else {
        if entries.len() >= MAX_ENTRIES {
            entries.remove(0);
        }
        entries.push((tag.to_owned(), left, top));
    }
    let mut text = String::new();
    for (name, x, y) in entries {
        let _ = writeln!(text, "{name} {x} {y}");
    }
    let tmp = tmp_path(&path);
    if let Err(err) = fs::write(&tmp, text) {
        warn_write_failure(&path, "write temporary file", &err);
        return;
    }
    if fs::rename(&tmp, &path).is_err() {
        let retried = if path.exists() && fs::remove_file(&path).is_ok() {
            fs::rename(&tmp, &path)
        } else {
            Err(std::io::Error::other("destination still locked"))
        };
        if let Err(err) = retried {
            warn_write_failure(&path, "atomic replace", &err);
            let _ = fs::remove_file(&tmp);
        }
    }
}

fn warn_write_failure(path: &Path, operation: &str, err: &std::io::Error) {
    opentaskbar_core::log::warn(format!(
        "Flyout journal write failed ({operation}) at {}: {err}; recovery may be degraded",
        path.display()
    ));
}

fn read_tags_inner(path: &Path) -> Vec<(String, i32, i32)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let tag = parts.next()?.to_owned();
            let left = i32::from_str(parts.next()?).ok()?;
            let top = i32::from_str(parts.next()?).ok()?;
            Some((tag, left, top))
        })
        .take(MAX_ENTRIES)
        .collect()
}

/// Returns the remembered position for a dock flyout, if any.
pub fn read_tag(tag: &str) -> Option<(i32, i32)> {
    read_tags_inner(&tag_journal_path())
        .into_iter()
        .find(|(name, _, _)| name == tag)
        .map(|(_, left, top)| (left, top))
}

/// Separate file for the reference-style flyout intent lines. Keeping it apart from
/// `flyout-positions.txt` preserves the native watchdog's four-field format.
fn kind_journal_path() -> PathBuf {
    journal_path().with_file_name("flyout-kind-journal.txt")
}

/// Persists the flyout kind/generation/sequence lines atomically (`*.tmp` + rename).
pub fn write_kind_records(records: &[FlyoutKindRecord]) {
    write_kind_records_to(&kind_journal_path(), records);
}

/// Testable/injectable variant of [`write_kind_records`].
pub fn write_kind_records_to(path: &Path, records: &[FlyoutKindRecord]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(err) = fs::create_dir_all(parent) {
        warn_write_failure(path, "create directory", &err);
        return;
    }
    let mut content = String::new();
    for record in records.iter().take(MAX_ENTRIES) {
        content.push_str(&record.to_line());
        content.push('\n');
    }
    let tmp = tmp_path(path);
    if let Err(err) = fs::write(&tmp, content) {
        warn_write_failure(path, "write temporary file", &err);
        return;
    }
    if fs::rename(&tmp, path).is_err() {
        let retried = if path.exists() && fs::remove_file(path).is_ok() {
            fs::rename(&tmp, path)
        } else {
            Err(std::io::Error::other("destination still locked"))
        };
        if let Err(err) = retried {
            warn_write_failure(path, "atomic replace", &err);
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Reads the reference-style flyout intent lines, skipping malformed ones.
#[must_use]
pub fn read_kind_records() -> Vec<FlyoutKindRecord> {
    read_kind_records_from(&kind_journal_path())
}

/// Testable/injectable variant of [`read_kind_records`].
#[must_use]
pub fn read_kind_records_from(path: &Path) -> Vec<FlyoutKindRecord> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .take(MAX_ENTRIES)
        .filter_map(FlyoutKindRecord::from_line)
        .collect()
}

/// Path of the reference-compatible flyout position journal.
pub fn journal_path() -> PathBuf {
    opentaskbar_core::paths::journal_path("flyout-positions.txt")
}

static FLYOUT_TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Atomic-write temp path for one journal write (`<name>.tmp-<pid>-<seq>`).
/// Both writers (`flyout_journal` and `flyout_writer`, via re-export) share
/// this helper, but every call gets a unique name: a single fixed `.tmp`
/// let racing writers clobber each other's temp file and delete the
/// winner's journal through the remove-then-rename fallback. The watchdog
/// only ever reads the journal path itself, never temp files.
#[must_use]
pub fn tmp_path(path: &Path) -> PathBuf {
    let sequence = FLYOUT_TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut file_name = path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_default();
    file_name.push(format!(".tmp-{}-{sequence}", std::process::id()));
    path.with_file_name(file_name)
}

/// Inserts or updates one position and rewrites the journal.
pub fn write(handle: usize, pid: u32, left: i32, top: i32) {
    if handle == 0 {
        return;
    }
    let mut positions = read();
    let updated = FlyoutPosition {
        handle,
        pid,
        left,
        top,
    };
    if let Some(existing) = positions.iter_mut().find(|p| p.handle == handle) {
        *existing = updated;
    } else if positions.len() < MAX_ENTRIES {
        positions.push(updated);
    }
    write_all(&positions);
}

/// Writes every position at once (at most MAX_ENTRIES entries).
pub fn write_all(positions: &[FlyoutPosition]) {
    write_all_to(&journal_path(), positions);
}

fn write_all_to(path: &Path, positions: &[FlyoutPosition]) {
    write_all_to_with_meta_inner(path, positions, None);
}

/// Writes the four-field journal plus `generation=<n> seq=<n>` tokens. The
/// legacy writer/reader and the native watchdog keep working unchanged: the
/// first four whitespace fields are identical.
pub fn write_all_with_meta(positions: &[FlyoutPosition], meta: JournalMeta) {
    write_all_to_with_meta(&journal_path(), positions, meta);
}

/// Injectable-path variant of [`write_all_with_meta`].
pub fn write_all_to_with_meta(path: &Path, positions: &[FlyoutPosition], meta: JournalMeta) {
    write_all_to_with_meta_inner(path, positions, Some(meta));
}

fn write_all_to_with_meta_inner(
    path: &Path,
    positions: &[FlyoutPosition],
    meta: Option<JournalMeta>,
) {
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(err) = fs::create_dir_all(parent) {
        warn_write_failure(path, "create directory", &err);
        return;
    }
    let mut content = String::new();
    for position in positions.iter().take(MAX_ENTRIES) {
        if position.handle == 0 {
            continue;
        }
        match meta {
            Some(meta) => {
                let _ = writeln!(
                    content,
                    "{} {} {} {} generation={} seq={}",
                    position.handle,
                    position.pid,
                    position.left,
                    position.top,
                    meta.generation,
                    meta.seq
                );
            }
            None => {
                let _ = writeln!(
                    content,
                    "{} {} {} {}",
                    position.handle, position.pid, position.left, position.top
                );
            }
        }
    }
    let tmp = tmp_path(path);
    if let Err(err) = fs::write(&tmp, content) {
        warn_write_failure(path, "write temporary file", &err);
        return;
    }
    // `std::fs::rename` replaces the destination on Windows via
    // MOVEFILE_REPLACE_EXISTING; keep the guarded retry for older behaviour.
    if fs::rename(&tmp, path).is_err() {
        let retried = if path.exists() && fs::remove_file(path).is_ok() {
            fs::rename(&tmp, path)
        } else {
            Err(std::io::Error::other("destination still locked"))
        };
        if let Err(err) = retried {
            warn_write_failure(path, "atomic replace", &err);
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Reads all valid positions from the journal (malformed lines are skipped).
#[must_use]
pub fn read() -> Vec<FlyoutPosition> {
    read_from(&journal_path())
}

fn read_from(path: &Path) -> Vec<FlyoutPosition> {
    read_from_with_meta(path)
        .into_iter()
        .map(|(position, _)| position)
        .collect()
}

/// Reads positions together with their optional `generation`/`seq` tokens.
/// A legacy four-field line yields [`JournalMeta::default`].
#[must_use]
pub fn read_with_meta() -> Vec<(FlyoutPosition, JournalMeta)> {
    read_from_with_meta(&journal_path())
}

/// Injectable-path variant of [`read_with_meta`].
#[must_use]
pub fn read_from_with_meta(path: &Path) -> Vec<(FlyoutPosition, JournalMeta)> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .take(MAX_ENTRIES)
        .filter_map(parse_position_line)
        .collect()
}

fn parse_position_line(line: &str) -> Option<(FlyoutPosition, JournalMeta)> {
    let mut words = line.split_whitespace();
    let handle: usize = parse_unsigned(words.next()?)?;
    let pid: u32 = parse_unsigned(words.next()?)?;
    let left = parse_signed(words.next()?)?;
    let top = parse_signed(words.next()?)?;
    let mut meta = JournalMeta::default();
    let (mut saw_generation, mut saw_seq) = (false, false);
    for word in words {
        let (key, value) = word.split_once('=')?;
        let number: u64 = parse_unsigned(value)?;
        match key {
            "generation" => {
                meta.generation = number;
                saw_generation = true;
            }
            "seq" => {
                meta.seq = number;
                saw_seq = true;
            }
            _ => return None,
        }
    }
    // A half-written metadata pair is as unusable as a truncated reference line.
    if saw_generation != saw_seq {
        return None;
    }
    // HWND 0 can never be restored; the reference journal drops it too.
    (handle != 0).then_some((
        FlyoutPosition {
            handle,
            pid,
            left,
            top,
        },
        meta,
    ))
}

fn parse_unsigned<T: FromStr>(text: &str) -> Option<T> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_signed(text: &str) -> Option<i32> {
    let digits = text.strip_prefix(|c| c == '+' || c == '-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Deletes the journal (called after a verified restore on normal exit).
pub fn clear() {
    clear_from(&journal_path());
}

fn clear_from(path: &Path) {
    let _ = fs::remove_file(path);
}

/// True when the HWND is alive and still owned by the recorded PID.
#[cfg(windows)]
pub fn is_current(position: &FlyoutPosition) -> bool {
    if position.handle == 0 || position.pid == 0 {
        return false;
    }
    let hwnd = position.handle as HWND;
    // SAFETY: `IsWindow` and `GetWindowThreadProcessId` are safe for any HWND value.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        let mut current_pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut current_pid);
        current_pid == position.pid
    }
}

/// Returns only still-valid flyout positions (same owning PID).
#[cfg(windows)]
pub fn read_valid() -> Vec<FlyoutPosition> {
    read().into_iter().filter(is_current).collect()
}

#[cfg(test)]
#[path = "../tests/unit/flyout_journal_tests.rs"]
mod tests;
