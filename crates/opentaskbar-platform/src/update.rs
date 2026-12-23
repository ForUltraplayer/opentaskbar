//! GitHub release lookup and in-place updates (`UpdateChecker.cs` parity).
//!
//! Release metadata and the binary itself are fetched with WinHTTP. Installation is
//! gated on a GitHub `sha256:` asset digest, file size, and the PE `MZ` magic before a
//! self-deleting native updater replaces the running executable.
#![allow(clippy::borrow_as_ptr, clippy::large_stack_arrays)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::duration_suboptimal_units, clippy::map_unwrap_or)]

#[cfg(not(feature = "store"))]
use std::ffi::OsString;
#[cfg(not(feature = "store"))]
use std::fs;
#[cfg(not(feature = "store"))]
use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;
use sha2::{Digest, Sha256};

#[path = "update_transaction.rs"]
mod transaction;
#[cfg(not(feature = "store"))]
#[path = "update_transport.rs"]
mod transport;

/// Inspect the native updater's durable record without modifying the installation.
pub fn inspect_update_transaction() {
    if cfg!(feature = "store") {
        return;
    }
    let Some(target) = get_executable_path() else {
        return;
    };
    match transaction::read(&target) {
        Ok(Some(record)) if !record.phase.terminal() => {
            opentaskbar_core::log::warn(format!(
                "Update transaction {} is at {:?} ({} to {}, result {}, reason {}, backup {}, digest {}).",
                record.id,
                record.phase,
                record.current,
                record.target,
                record.result,
                record.error,
                record.backup_pid,
                record.sha256
            ));
        }
        Err(error) => {
            opentaskbar_core::log::warn(format!("Cannot read update transaction: {error}"));
        }
        _ => {}
    }
}

/// Called after the main dock and its taskbar safety checks have succeeded.
/// An active native updater keeps ownership of its record through the lock.
pub fn recover_update_transaction_after_startup() -> bool {
    use transaction::Phase;
    if cfg!(feature = "store") {
        return true;
    }
    let Some(target) = get_executable_path() else {
        return true;
    };
    let Ok(Some(record)) = transaction::read(&target) else {
        return true;
    };
    if record.phase.terminal()
        && ![
            transaction::backup_path(&target, record.backup_pid),
            transaction::recovery_path(&target, "update-restore", &record.id),
            transaction::recovery_path(&target, "update-displaced", &record.id),
            transaction::recovery_path(&target, "update-helper-staging", &record.id),
            transaction::recovery_path(&target, "update-recovery", &record.id),
        ]
        .iter()
        .any(|path| std::fs::symlink_metadata(path).is_ok())
    {
        return true;
    }
    let _lock = match transaction::lock(&target) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return false,
        Err(error) => {
            opentaskbar_core::log::warn(format!("Cannot lock update recovery: {error}"));
            return true;
        }
    };
    let Ok(Some(record)) = transaction::read(&target) else {
        return true;
    };
    let Ok(digest) = transaction::executable_digest(&target) else {
        return true;
    };
    let current = Version::parse(CURRENT_VERSION);
    let original = current.is_some()
        && current == Version::parse(&record.current)
        && digest.eq_ignore_ascii_case(&record.previous_sha256);
    let installed = current.is_some()
        && current == Version::parse(&record.target)
        && digest.eq_ignore_ascii_case(&record.sha256);
    let resolution = transaction::resolve_started_image(record.phase, original, installed);
    let final_phase = if let Some((phase, result, error)) = resolution {
        if let Err(error) = transaction::finish(&target, &record, phase, result, error) {
            opentaskbar_core::log::warn(format!("Could not resolve interrupted update: {error}"));
            return true;
        }
        phase
    } else {
        record.phase
    };
    let verified_outcome = match final_phase {
        Phase::Completed => installed,
        Phase::RolledBack | Phase::Failed => original,
        _ => false,
    };
    if verified_outcome {
        if final_phase != Phase::Failed {
            let _ = transaction::remove_verified(
                &transaction::backup_path(&target, record.backup_pid),
                &record.previous_sha256,
            );
            let _ = transaction::remove_verified(
                &transaction::recovery_path(&target, "update-displaced", &record.id),
                &record.sha256,
            );
            let _ = transaction::remove_verified(
                &transaction::recovery_path(&target, "update-restore", &record.id),
                &record.previous_sha256,
            );
        }
        let _ = transaction::remove_verified(
            &transaction::recovery_path(&target, "update-recovery", &record.id),
            &record.helper_sha256,
        );
        let _ = transaction::remove_verified(
            &transaction::recovery_path(&target, "update-helper-staging", &record.id),
            &record.helper_sha256,
        );
    }
    true
}

#[cfg(all(windows, not(feature = "store")))]
type UpdateLock = std::os::windows::io::OwnedHandle;

#[cfg(all(not(windows), not(feature = "store")))]
type UpdateLock = ();

/// The named object stays open through download and helper handoff. The native
/// destination lock separately serializes the executable replacement.
#[cfg(all(windows, not(feature = "store")))]
fn acquire_update_lock(target: &Path) -> Option<UpdateLock> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, SetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let identity = target.to_string_lossy().to_lowercase();
    let digest = transaction::hex_digest(&Sha256::digest(identity.as_bytes()));
    let name: Vec<u16> = format!("Global\\OpenTaskbar.Update.{digest}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: the name is NUL-terminated and remains live for the call. The
    // thread-local error is read immediately after creating the object.
    let (handle, error) = unsafe {
        SetLastError(0);
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        (handle, GetLastError())
    };
    if handle.is_null() {
        return None;
    }
    // SAFETY: CreateMutexW returned a new owned handle, even if the object existed.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.cast()) };
    (error != ERROR_ALREADY_EXISTS).then_some(handle)
}

#[cfg(all(not(windows), not(feature = "store")))]
fn acquire_update_lock(_: &Path) -> Option<UpdateLock> {
    None
}

#[cfg(not(feature = "store"))]
pub fn authorize_update_shutdown(pid: u32) -> bool {
    use std::io::Read;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    let Some(target) = get_executable_path() else {
        return false;
    };
    let Ok(Some(record)) = transaction::read(&target) else {
        return false;
    };
    if pid == 0 || record.backup_pid != pid || record.phase != transaction::Phase::AwaitingShutdown
    {
        return false;
    }
    // SAFETY: OpenProcess returns an owned handle on success.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    // SAFETY: ownership of the newly opened handle is transferred exactly once.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    use std::os::windows::io::AsRawHandle;
    let mut path = [0u16; 32768];
    let mut length = path.len() as u32;
    // SAFETY: the buffer and length are valid for the duration of the query.
    if unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
    } == 0
    {
        return false;
    }
    use std::os::windows::ffi::OsStringExt;
    let Some(path) = path.get(..length as usize) else {
        return false;
    };
    let path = PathBuf::from(OsString::from_wide(path));
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
    else {
        return false;
    };
    let mut bytes = Vec::with_capacity(UPDATER_BYTES.len());
    file.take(UPDATER_BYTES.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes == UPDATER_BYTES
}

#[cfg(feature = "store")]
pub fn authorize_update_shutdown(_pid: u32) -> bool {
    false
}

#[cfg(not(feature = "store"))]
use crate::http::{self, Proxy};

pub const REPOSITORY: &str = "alztrk/opentaskbar";
pub const RELEASES_PAGE: &str = "https://github.com/alztrk/opentaskbar/releases/latest";
/// Single source of truth for the shipped version (e.g. `0.3.5-dev` or `0.3.5-stable`).
pub const CURRENT_VERSION: &str = env!("OT_RELEASE_VERSION");
/// User-facing version label shown in Settings → About and update status text.
pub const DISPLAY_VERSION: &str = env!("OT_DISPLAY_VERSION");
#[cfg(not(feature = "store"))]
const MAX_METADATA_BYTES: usize = 512 * 1024;
/// Payload download limit, shared with the signed manifest's `size` bound.
pub(crate) const MAX_PAYLOAD_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub tag: String,
    pub url: String,
    pub download_url: Option<String>,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

fn format_display_version(tag: &str) -> String {
    let trimmed = tag.trim();
    let stripped = trimmed.trim_start_matches(['v', 'V']);
    if stripped.is_empty() {
        trimmed.to_owned()
    } else {
        format!("v{stripped}")
    }
}

#[cfg(test)]
fn is_newer_for(candidate: &str, current: Version) -> bool {
    Version::parse(candidate).is_some_and(|version| version.is_update_for(current))
}

/// Streams a GET response into `sink` and returns the HTTP status code.
///
/// Release binaries are ~10+ MB, so send/receive keep the full five-minute
/// budget while resolve/connect stay short. The shared core owns the WinHTTP
/// handles; only the caller-specific policy is configured here.
#[cfg(not(feature = "store"))]
fn http_get<F: FnMut(&[u8])>(
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    sink: F,
) -> Option<u32> {
    let mut cfg = http::HttpCfg::new(format!("OpenTaskbar/{CURRENT_VERSION}"));
    cfg.timeouts = [5_000, 5_000, 300_000, 300_000];
    // The API endpoint is fixed. A redirect must not change its origin.
    cfg.follow_redirects = false;
    cfg.headers = headers
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    http::request(&cfg, host, path, "GET", sink)
}

fn select_asset<'a>(assets: &'a [Value], architecture: &str, tag: &str) -> Option<&'a Value> {
    let short = format!("OpenTaskbar-{architecture}.exe");
    let versioned = format!("OpenTaskbar-{tag}-win-{architecture}.exe");
    assets.iter().find(|asset| {
        let Some(name) = asset.get("name").and_then(Value::as_str) else {
            return false;
        };
        name == short || name == versioned
    })
}

/// Maximum accepted release tag length, shared with the signed manifest.
pub(crate) const MAX_TAG_BYTES: usize = 128;

pub(crate) fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= MAX_TAG_BYTES
        && tag.starts_with('v')
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && Version::parse(tag).is_some()
}

fn release_page_for_tag(tag: &str) -> String {
    if valid_tag(tag) {
        return format!("https://github.com/{REPOSITORY}/releases/tag/{tag}");
    }
    releases_page()
}

fn parse_release_candidate(root: &Value) -> Option<(Version, Release)> {
    if root.get("draft").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let tag = root
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let parsed = Version::parse(&tag)?;
    let url = release_page_for_tag(&tag);
    let architecture = if cfg!(target_arch = "x86_64") {
        "x64"
    } else {
        "x86"
    };
    let asset = root
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|assets| select_asset(assets, architecture, &tag));
    Some((
        parsed,
        Release {
            version: format_display_version(&tag),
            tag,
            url,
            download_url: asset
                .and_then(|a| a.get("browser_download_url"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            size: asset.and_then(|a| a.get("size")).and_then(Value::as_u64),
            sha256: asset
                .and_then(|a| a.get("digest"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
    ))
}

fn is_prerelease(root: &Value) -> bool {
    root.get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn published_at(root: &Value) -> Option<&str> {
    let date = root.get("published_at")?.as_str()?;
    // GitHub timestamps are UTC RFC3339, with second precision.
    (date.len() == 20 && date.ends_with('Z') && date.is_ascii()).then_some(date)
}

fn same_base_commits(candidate: Version, current: Version) -> bool {
    candidate.padded() == current.padded()
        && matches!(candidate.channel, ReleaseChannel::Commit(_))
        && matches!(current.channel, ReleaseChannel::Commit(_))
}

fn installed_publication(items: &[Value], current: Version) -> Option<&str> {
    items.iter().find_map(|item| {
        let (version, _) = parse_release_candidate(item)?;
        (version == current).then(|| published_at(item)).flatten()
    })
}

/// Parses a single GitHub release JSON document for a specific installed version.
pub fn parse_release_for(json: &str, current: Version) -> Option<Release> {
    let root: Value = serde_json::from_str(json).ok()?;
    let (version, release) = parse_release_candidate(&root)?;
    if current.channel == ReleaseChannel::Stable && is_prerelease(&root) {
        return None;
    }
    version.is_update_for(current).then_some(release)
}

/// Parses a GitHub release list, comparing same-base commit builds by publication
/// time, never by the numerical or lexical order of the SHA.
pub fn parse_releases_list(json: &str, current: Version) -> Option<Release> {
    parse_releases_list_with_date(json, current, None)
}

fn parse_releases_list_with_date(
    json: &str,
    current: Version,
    installed_date: Option<&str>,
) -> Option<Release> {
    let items = serde_json::from_str::<Value>(json).ok()?;
    let array = items.as_array()?;
    let installed_date = installed_publication(array, current).or(installed_date);
    array
        .iter()
        .filter_map(|item| {
            let (version, release) = parse_release_candidate(item)?;
            if current.channel == ReleaseChannel::Stable && is_prerelease(item) {
                return None;
            }
            let date = published_at(item);
            let eligible = if same_base_commits(version, current) {
                version != current && installed_date.zip(date).is_some_and(|(old, new)| new > old)
            } else {
                version.is_update_for(current)
            };
            if !eligible {
                return None;
            }
            let mut rank = version;
            if matches!(rank.channel, ReleaseChannel::Commit(_)) {
                rank.channel = ReleaseChannel::Commit(0);
            }
            Some((rank.cmp_key(), date, release))
        })
        .max_by(|(left, left_date, _), (right, right_date, _)| {
            left.cmp(right).then_with(|| left_date.cmp(right_date))
        })
        .map(|(_, _, release)| release)
}

#[cfg(test)]
/// Parses a GitHub release JSON document and returns it only when it is newer.
pub fn parse_release(json: &str) -> Option<Release> {
    parse_release_for(json, Version::current())
}

/// `Ok(None)` means up to date; `Err(())` means GitHub could not be reached.
///
/// Packaged/MSIX builds are intentionally short-circuited: their updates are
/// delivered by the Store, and `GetCurrentPackageFullName` reports success with
/// `ERROR_INSUFFICIENT_BUFFER (122)` on the length query.
#[allow(clippy::result_unit_err)] // `Err(())` is the documented unreachable sentinel.
pub fn find_newer() -> Result<Option<Release>, ()> {
    find_newer_packaged_guard()
}

/// Packaged-build guard used by `find_newer()`.
#[allow(clippy::result_unit_err)]
pub fn find_newer_packaged_guard() -> Result<Option<Release>, ()> {
    find_newer_with_packaged(!supports_in_app_updates())
}

/// Testable core of the packaged guard: a Store build always reports "no
/// update" without touching the network.
#[cfg(feature = "store")]
fn find_newer_with_packaged(_packaged: bool) -> Result<Option<Release>, ()> {
    Ok(None)
}

/// Testable core of the packaged guard: a Store build always reports "no
/// update" without touching the network.
#[cfg(not(feature = "store"))]
fn find_newer_with_packaged(packaged: bool) -> Result<Option<Release>, ()> {
    if packaged {
        return Ok(None);
    }
    find_newer_github()
}

#[cfg(not(feature = "store"))]
fn find_newer_github() -> Result<Option<Release>, ()> {
    let current = Version::current();
    // Stable installs follow `/releases/latest` (prereleases excluded by GitHub).
    // Dev installs inspect recent releases so they receive both newer `-dev`
    // prereleases and graduation to `-stable`.
    let endpoint = if current.channel == ReleaseChannel::Stable {
        format!("/repos/{REPOSITORY}/releases/latest")
    } else {
        format!("/repos/{REPOSITORY}/releases?per_page=20")
    };
    let json = fetch_release_json(&endpoint)?;
    if current.channel == ReleaseChannel::Stable {
        return Ok(parse_release_for(&json, current));
    }
    // Older installed builds may have fallen outside the recent-release window.
    // Retrieve the exact installed tag before comparing same-base commit builds.
    let items: Value = serde_json::from_str(&json).map_err(|_| ())?;
    if matches!(current.channel, ReleaseChannel::Commit(_))
        && items
            .as_array()
            .and_then(|items| installed_publication(items, current))
            .is_none()
    {
        let endpoint = format!("/repos/{REPOSITORY}/releases/tags/v{current}");
        if let Ok(old) = fetch_release_json(&endpoint)
            && let Ok(value) = serde_json::from_str::<Value>(&old)
            && parse_release_candidate(&value).is_some_and(|(version, _)| version == current)
        {
            return Ok(parse_releases_list_with_date(
                &json,
                current,
                published_at(&value),
            ));
        }
    }
    Ok(parse_releases_list(&json, current))
}

#[cfg(not(feature = "store"))]
fn fetch_release_json(endpoint: &str) -> Result<String, ()> {
    let mut body = Vec::new();
    let status = http_get(
        "api.github.com",
        endpoint,
        &[
            ("User-Agent", &format!("OpenTaskbar/{CURRENT_VERSION}")),
            ("Accept", "application/vnd.github+json"),
        ],
        |chunk| {
            if body.len() < MAX_METADATA_BYTES {
                let remaining = MAX_METADATA_BYTES - body.len();
                body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
        },
    )
    .ok_or(())?;
    if !(200..300).contains(&status) {
        return Err(());
    }
    String::from_utf8(body).map_err(|_| ())
}

/// Constant-time digest comparison: the number of compared bytes never depends
/// on where the first mismatch occurs.
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests;

// ---- reference update-checker parity ----

pub const USER_AGENT: &str = "OpenTaskbar";

/// GitHub releases page (helper; `RELEASES_PAGE` is the canonical constant).
pub fn releases_page() -> String {
    format!("https://github.com/{REPOSITORY}/releases/latest")
}

/// Release channel derived from the tag suffix (`-dev`, `-dev.N`, `-stable`, or legacy unsuffixed).
///
/// Legacy channels precede commit builds; stable supersedes all development builds.
/// SHA ordering is never used to decide upgrades between commit builds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReleaseChannel {
    /// Development channel (`-dev` or `-dev.N`).
    Dev(u32),
    /// Legacy prerelease suffixes such as `-beta.1` or `-rc.1`.
    Prerelease(u32),
    /// Eight hexadecimal characters identifying a development build.
    Commit(u32),
    /// Stable channel (`-stable` or legacy unsuffixed tags such as `v0.3.4`).
    #[default]
    Stable,
}

impl ReleaseChannel {
    fn parse(suffix: Option<&str>) -> Option<Self> {
        let Some(raw) = suffix else {
            return Some(Self::Stable);
        };
        let clean = raw.split('+').next().unwrap_or(raw).trim();
        if clean.is_empty() {
            return None;
        }
        let lower = clean.to_ascii_lowercase();
        if lower == "stable" {
            return Some(Self::Stable);
        }
        if lower == "dev" {
            return Some(Self::Dev(0));
        }
        if let Some(rest) = lower.strip_prefix("dev.") {
            let seq = rest.parse::<u32>().ok()?;
            return Some(Self::Dev(seq));
        }
        if lower.len() == 8 && lower.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return u32::from_str_radix(&lower, 16).ok().map(Self::Commit);
        }
        let seq = lower
            .rsplit('.')
            .next()
            .and_then(|part| part.parse::<u32>().ok())
            .unwrap_or(0);
        Some(Self::Prerelease(seq))
    }
}

/// Semver-like version with channel awareness and legacy unsuffixed compatibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub revision: u32,
    pub channel: ReleaseChannel,
}

impl Version {
    pub fn parse(tag: &str) -> Option<Self> {
        let trimmed = tag.trim().trim_start_matches(['v', 'V']);
        let without_meta = trimmed.split('+').next().unwrap_or(trimmed);
        let (numeric, suffix) = match without_meta.split_once('-') {
            Some((num, pre)) => (num, Some(pre)),
            None => (without_meta, None),
        };
        let channel = ReleaseChannel::parse(suffix)?;
        let parts: Vec<u32> = numeric
            .split('.')
            .map(|part| part.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()?;
        if parts.is_empty() || parts.len() > 4 {
            return None;
        }
        Some(Self {
            major: parts[0],
            minor: *parts.get(1).unwrap_or(&0),
            build: *parts.get(2).unwrap_or(&0),
            revision: *parts.get(3).unwrap_or(&0),
            channel,
        })
    }

    pub fn current() -> Self {
        Self::parse(CURRENT_VERSION).unwrap_or_default()
    }

    pub fn padded(self) -> (u32, u32, u32, u32) {
        (self.major, self.minor, self.build, self.revision)
    }

    pub fn cmp_key(self) -> (u32, u32, u32, u32, ReleaseChannel) {
        (
            self.major,
            self.minor,
            self.build,
            self.revision,
            self.channel,
        )
    }

    /// Returns `true` when `self` is a valid upgrade over `current`.
    /// Stable installs only accept stable releases; dev installs accept both newer dev and stable.
    pub fn is_update_for(self, current: Self) -> bool {
        if current.channel == ReleaseChannel::Stable && self.channel != ReleaseChannel::Stable {
            return false;
        }
        if same_base_commits(self, current) {
            return false;
        }
        self.cmp_key() > current.cmp_key()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.revision == 0 {
            write!(f, "{}.{}.{}", self.major, self.minor, self.build)?;
        } else {
            write!(
                f,
                "{}.{}.{}.{}",
                self.major, self.minor, self.build, self.revision
            )?;
        }
        match self.channel {
            ReleaseChannel::Dev(0) => f.write_str("-dev"),
            ReleaseChannel::Dev(n) => write!(f, "-dev.{n}"),
            ReleaseChannel::Prerelease(0) => f.write_str("-pre"),
            ReleaseChannel::Prerelease(n) => write!(f, "-pre.{n}"),
            ReleaseChannel::Commit(sha) => write!(f, "-{sha:08x}"),
            ReleaseChannel::Stable => f.write_str("-stable"),
        }
    }
}

/// `Release` view: the same release with a parsed [`Version`] and an `i64` size.
///
/// The canonical [`Release`] keeps the String version consumed by the settings UI; use
/// `Release::from(detailed)` (or [`DetailedRelease`]) for the typed shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailedRelease {
    pub version: Version,
    pub tag: String,
    pub url: String,
    pub download_url: Option<String>,
    pub size: Option<i64>,
    pub sha256: Option<String>,
}

/// Builds the typed release shape from the canonical release used by the UI.
impl From<&Release> for DetailedRelease {
    fn from(release: &Release) -> Self {
        Self {
            version: Version::parse(&release.version).unwrap_or_default(),
            tag: release.tag.clone(),
            url: release.url.clone(),
            download_url: release.download_url.clone(),
            size: release.size.map(|value| value as i64),
            sha256: release.sha256.clone(),
        }
    }
}

impl Release {
    /// Typed view of the canonical String version.
    pub fn version_struct(&self) -> Option<Version> {
        Version::parse(&self.version)
    }

    /// comparison against a parsed current version.
    pub fn is_newer_than(&self, current: Version) -> bool {
        self.version_struct()
            .is_some_and(|version| version.is_update_for(current))
    }
}

impl DetailedRelease {
    pub fn is_newer_than(&self, current: Version) -> bool {
        self.version.is_update_for(current)
    }
}

impl From<DetailedRelease> for Release {
    fn from(value: DetailedRelease) -> Self {
        Self {
            version: format_display_version(&value.tag),
            tag: value.tag,
            url: value.url,
            download_url: value.download_url,
            size: value.size.map(|size| size.max(0) as u64),
            sha256: value.sha256,
        }
    }
}

/// `GetCurrentPackageFullName` status codes used by the packaged guard.
pub const ERROR_SUCCESS_I32: i32 = 0;
/// Returned with a null buffer when the caller *is* packaged: the buffer is too
/// small, but the length query itself succeeded. Treating this as "unpackaged"
/// was the original bug that let Store builds run the GitHub updater.
pub const ERROR_INSUFFICIENT_BUFFER_I32: i32 = 122;
/// `APPMODEL_ERROR_NO_PACKAGE`: the caller is a portable build.
pub const APPMODEL_ERROR_NO_PACKAGE_I32: i32 = 15700;

/// Pure classifier for the `GetCurrentPackageFullName` status code.
pub fn status_means_packaged(status: i32) -> bool {
    status == ERROR_SUCCESS_I32 || status == ERROR_INSUFFICIENT_BUFFER_I32
}

/// Detects an MSIX/Store install via `GetCurrentPackageFullName` (kernel32, dynamically loaded).
pub fn is_packaged() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let kernel = "kernel32.dll\0".encode_utf16().collect::<Vec<_>>();
        let function = b"GetCurrentPackageFullName\0";
        // SAFETY: kernel32 is loaded for the lifetime of the process; the
        // function pointer signature matches GetCurrentPackageFullName(UINT32*, PWSTR).
        unsafe {
            let module = GetModuleHandleW(kernel.as_ptr());
            if module.is_null() {
                return false;
            }
            let Some(address) = GetProcAddress(module, function.as_ptr().cast()) else {
                return false;
            };
            let get: unsafe extern "system" fn(*mut u32, *mut u16) -> i32 =
                std::mem::transmute(address);
            let mut length: u32 = 0;
            // With a null buffer a packaged process gets 122 (ERROR_INSUFFICIENT_BUFFER),
            // while a portable process gets 15700 (APPMODEL_ERROR_NO_PACKAGE).
            status_means_packaged(get(&mut length, std::ptr::null_mut()))
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Store-managed installs have no in-app updater.
#[cfg(feature = "store")]
pub fn supports_in_app_updates() -> bool {
    false
}

/// Store-managed installs have no in-app updater.
#[cfg(not(feature = "store"))]
pub fn supports_in_app_updates() -> bool {
    !is_packaged()
}

fn architecture() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "x64"
    } else {
        "x86"
    }
}

/// Parses a GitHub `releases/latest` response; returns `None` when not newer.
pub fn parse_release_detailed(
    json: &str,
    current: Version,
    arch: Option<&str>,
) -> Option<DetailedRelease> {
    let root: Value = serde_json::from_str(json).ok()?;
    let tag = root
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let version = Version::parse(&tag)?;
    if root.get("draft").and_then(Value::as_bool).unwrap_or(false)
        || (current.channel == ReleaseChannel::Stable && is_prerelease(&root))
    {
        return None;
    }
    let url = release_page_for_tag(&tag);
    let (download_url, size, sha256) = root
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|assets| select_asset(assets, arch.unwrap_or(architecture()), &tag))
        .map(|asset| {
            (
                asset
                    .get("browser_download_url")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                asset.get("size").and_then(Value::as_i64),
                asset
                    .get("digest")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            )
        })
        .unwrap_or((None, None, None));
    let release = DetailedRelease {
        version,
        tag,
        url,
        download_url,
        size,
        sha256,
    };
    release.is_newer_than(current).then_some(release)
}

/// Running executable path, with a fallback to the current process module path.
pub fn get_executable_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .filter(|path| path.is_file())
        .or_else(|| {
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
                let mut buffer = [0u16; 32768];
                // SAFETY: the buffer is large enough for any Windows path; null handle means self.
                let len = unsafe {
                    GetModuleFileNameW(
                        std::ptr::null_mut(),
                        buffer.as_mut_ptr(),
                        buffer.len() as u32,
                    )
                } as usize;
                if len > 0 && len < buffer.len() {
                    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
                    path.is_file().then_some(path)
                } else {
                    None
                }
            }
            #[cfg(not(windows))]
            {
                None
            }
        })
}

/// True when `lower` ends with `marker` followed by a numeric pid suffix
/// (the native updater's `<exe>.new.<pid>` / `<exe>.bak.<pid>` siblings).
fn has_numeric_pid_suffix(lower: &str, marker: &str) -> bool {
    lower.rsplit_once(marker).is_some_and(|(_, suffix)| {
        !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// True for a zero-byte leftover beside the running executable: a previous
/// release asset file (`OpenTaskbar-<tag>-win-<arch>.exe`), one of the
/// native updater's sibling artifacts (`<exe>.new.<pid>`, `<exe>.bak.<pid>`,
/// `<exe>.update-lock`), or the updater's writability probe file
/// (`.opentaskbar-update-<nonce>.tmp`). The updater-sibling patterns match
/// any `opentaskbar*` stem, not just the current exe name: a still-running
/// instance launched under the previous (renamed-away) name resolves its
/// update target to that original path and leaves its siblings beside the
/// renamed executable (issue #405). Never matches the running executable.
#[must_use]
pub fn is_stray_empty_release_artifact(file_name: &str, len: u64, current_exe_name: &str) -> bool {
    if len != 0 || file_name.eq_ignore_ascii_case(current_exe_name) {
        return false;
    }
    let lower = file_name.to_ascii_lowercase();
    let current_lower = current_exe_name.to_ascii_lowercase();
    let release_asset = lower.starts_with("opentaskbar-")
        && std::path::Path::new(&lower)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    let updater_sibling = lower.starts_with("opentaskbar")
        && (lower.ends_with(".update-lock")
            || has_numeric_pid_suffix(&lower, ".new.")
            || has_numeric_pid_suffix(&lower, ".bak."));
    let writability_probe = lower.starts_with(".opentaskbar-update-")
        && std::path::Path::new(&lower)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"));
    release_asset
        || updater_sibling
        || writability_probe
        || has_numeric_pid_suffix(&lower, &format!("{current_lower}.new."))
        || has_numeric_pid_suffix(&lower, &format!("{current_lower}.bak."))
        || lower == format!("{current_lower}.update-lock")
}

/// A directory entry that points somewhere else (symlink, Windows junction or
/// any other reparse point) must not be descended into by cleanup code.
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Removes staging directories left behind by an aborted updater hand-off.
///
/// The staging lease is held by the downloader and then the native updater.
/// Retain abandoned records for diagnostics before reclaiming known files.
pub fn cleanup_stale_update_dirs() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, SystemTime};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

    const STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_prefix("OpenTaskbar-update-"))
        else {
            continue;
        };
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        // A junction or symlink in the temp folder must never be followed:
        // deleting "payload.exe" through it would reach another directory.
        if is_reparse_point(&metadata) {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if metadata.is_dir()
            && now
                .duration_since(modified)
                .is_ok_and(|age| age >= STALE_AFTER)
        {
            let lease_path = path.join(".active");
            let Ok(lease) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&lease_path)
            else {
                continue;
            };
            if lease
                .metadata()
                .is_ok_and(|metadata| is_reparse_point(&metadata))
                || !transaction::read(&path.join("payload.exe")).is_ok_and(|record| {
                    record.is_some_and(|record| record.id.eq_ignore_ascii_case(id))
                })
            {
                continue;
            }
            // Only the files this app creates are removed, and the
            // directory is removed only when that leaves it empty. Anything
            // else (a locked helper, an unexpected file, a reparse point) is
            // left untouched rather than deleted blindly.
            for file in [
                "payload.exe",
                "OpenTaskbarUpdater.exe",
                "payload.exe.update-state",
            ] {
                let _ = std::fs::remove_file(path.join(file));
            }
            drop(lease);
            let _ = std::fs::remove_file(lease_path);
            let _ = std::fs::remove_dir(&path);
        }
    }
}

/// Removes stray zero-byte release/updater artifacts beside the running
/// executable (issue #405). Best-effort: failures are ignored.
pub fn cleanup_stray_empty_release_artifacts() {
    let Some(exe) = get_executable_path() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let current_name = exe
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if is_stray_empty_release_artifact(&name, metadata.len(), &current_name)
            && std::fs::remove_file(entry.path()).is_ok()
        {
            opentaskbar_core::log::info(format!(
                "Removed stray empty release artifact: {}",
                entry.path().display()
            ));
        }
    }
}

#[cfg(test)]
mod stray_artifact_tests {
    use super::is_stray_empty_release_artifact;

    #[test]
    fn matches_empty_release_assets_and_updater_leftovers_only() {
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.EXE",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar.exe.new.1234",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar.exe.update-lock",
            0,
            "OpenTaskbar.exe"
        ));
        // Siblings left by a still-running instance under the previous name
        // (renamed away): matched by stem, not by the current exe name.
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe.new.4321",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe.bak.4321",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe.update-lock",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(is_stray_empty_release_artifact(
            ".opentaskbar-update-1f2e3d.tmp",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "OpenTaskbar.exe.new.backup",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "something.new.1234",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe.new.4321",
            7_342_080,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "OpenTaskbar-v0.3.5-a85bc7fb-win-x64.exe",
            7_342_080,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "OpenTaskbar.exe",
            0,
            "OpenTaskbar.exe"
        ));
        assert!(!is_stray_empty_release_artifact(
            "notes.txt",
            0,
            "OpenTaskbar.exe"
        ));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// The native updater was launched. Installation is verified separately.
    pub handoff_started: bool,
    pub error_key: Option<&'static str>,
    pub http_status: Option<i32>,
}

impl UpdateOutcome {
    fn failure(error_key: &'static str, http_status: Option<i32>) -> Self {
        Self {
            handoff_started: false,
            error_key: Some(error_key),
            http_status,
        }
    }
}

/// Downloads, verifies, and applies an update using the embedded native `OpenTaskbarUpdater.exe`.
///
/// Elevates via UAC only when the target folder is not writable by the current user.
pub fn apply_in_place(release: &DetailedRelease) -> UpdateOutcome {
    apply_update(release, false, false)
}

/// Downloads and applies an update, forcing elevation via `ShellExecuteW("runas")`.
pub fn apply_with_elevation(release: &DetailedRelease) -> UpdateOutcome {
    apply_update(release, true, false)
}

/// Store builds receive updates through Microsoft Store; the background updater is compiled out.
#[cfg(feature = "store")]
pub fn start_background_watcher() {}

/// Wake source for the background update watcher: its 15 s startup settle and
/// 4 h check interval become interruptible waits instead of threads parked in
/// `sleep`, so a shutdown request exits immediately.
#[cfg(not(feature = "store"))]
static UPDATE_WATCH_STOP: std::sync::OnceLock<opentaskbar_core::threads::StopSignal> =
    std::sync::OnceLock::new();

#[cfg(not(feature = "store"))]
fn update_watch_stop() -> &'static opentaskbar_core::threads::StopSignal {
    UPDATE_WATCH_STOP.get_or_init(opentaskbar_core::threads::StopSignal::new)
}

/// Join handle of the background update watcher, taken by
/// [`stop_background_watcher`].
#[cfg(not(feature = "store"))]
static UPDATE_WATCH_JOIN: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(None);

/// Stops the background update watcher, if it started, and joins it within
/// `timeout`. Idempotent. The watcher's waits are [`StopSignal`] waits, so a
/// parked thread exits immediately instead of sleeping out its interval.
///
/// [`StopSignal`]: opentaskbar_core::threads::StopSignal
#[cfg(not(feature = "store"))]
pub fn stop_background_watcher(timeout: std::time::Duration) -> bool {
    if let Some(stop) = UPDATE_WATCH_STOP.get() {
        stop.request();
    }
    let handle = UPDATE_WATCH_JOIN
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    handle.is_none_or(|handle| opentaskbar_core::threads::join_with_deadline(handle, timeout))
}

/// Store builds receive updates through Microsoft Store; there is no watcher.
#[cfg(feature = "store")]
pub fn stop_background_watcher(_timeout: std::time::Duration) -> bool {
    true
}

/// Whether the background update watcher should attempt a network check now. While the
/// system has confirmed it is offline the attempt is skipped instead of waiting for
/// resolve/connect timeouts that cannot succeed.
#[cfg(not(feature = "store"))]
fn should_check_for_update(check_updates: bool, offline: bool) -> bool {
    check_updates && !offline
}

/// Starts the lightweight background update watcher thread (0% idle CPU).
///
/// Checks shortly after startup and every 4 hours thereafter while `CheckUpdates` is enabled.
/// When a newer release is found:
/// - if `AutoUpdate` is enabled: downloads, verifies SHA-256 + PE header, and hands off to
///   `OpenTaskbarUpdater.exe` which gracefully closes the app, swaps the binary with `.bak`
///   rollback protection, and launches the new version;
/// - otherwise: displays a single deduplicated Action Center toast notification.
#[cfg(not(feature = "store"))]
pub fn start_background_watcher() {
    if !supports_in_app_updates() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-updater".into())
        .spawn(|| {
            use std::time::Duration;
            let stop = update_watch_stop();
            // The watcher is background polling: while the machine is confirmed offline the
            // shared HTTP client holds its requests back instead of resolving and connecting.
            let _background = crate::connectivity::background_scope(true);
            // Reclaim staging directories an aborted updater hand-off left in
            // the temp folder before this process starts a new attempt.
            cleanup_stale_update_dirs();
            // Let the dock settle on startup before hitting the network.
            if stop.wait_timeout(Duration::from_secs(15)) {
                return;
            }
            const CHECK_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
            // While locked or display-off, retry cheaply so the deferred check runs
            // soon after resume instead of a whole interval later.
            const SUSPENDED_RETRY_INTERVAL: Duration = Duration::from_secs(60);
            let mut last_notified_tag: Option<String> = None;
            loop {
                let settings = opentaskbar_core::settings::try_load_from(
                    &opentaskbar_core::paths::settings_path(),
                )
                .ok();
                let check_updates = settings.as_ref().is_none_or(|s| s.check_updates);
                let suspended = crate::session_state::is_suspended();
                let due = should_check_for_update(check_updates, crate::connectivity::is_offline())
                    && !suspended;
                if due && let Ok(Some(release)) = find_newer() {
                    if settings.is_some_and(|settings| settings.auto_update) {
                        opentaskbar_core::log::info(format!(
                            "Auto-update found {}, downloading and verifying...",
                            release.version
                        ));
                        let outcome = apply_update(&DetailedRelease::from(&release), false, true);
                        if outcome.handoff_started {
                            opentaskbar_core::log::info(format!(
                                "Native updater launched for {}; waiting for clean shutdown.",
                                release.version
                            ));
                            if stop.wait_timeout(Duration::from_secs(4 * 60 * 60)) {
                                return;
                            }
                            continue;
                        }
                        opentaskbar_core::log::warn(format!(
                            "Auto-update for {} failed ({:?}); will notify user.",
                            release.version, outcome.error_key
                        ));
                    }
                    if last_notified_tag.as_deref() != Some(release.tag.as_str()) {
                        let title = opentaskbar_core::i18n::t(
                            opentaskbar_core::i18n::Key::UpdateAvailableTitle,
                        );
                        let body = opentaskbar_core::i18n::t(
                            opentaskbar_core::i18n::Key::UpdateToastBody.args(&[&release.version]),
                        );
                        let action = opentaskbar_core::i18n::t(
                            opentaskbar_core::i18n::Key::UpdateDownload.args(&[&release.version]),
                        );
                        crate::toast::show_update_toast(title, &body, &action, &release.url);
                        last_notified_tag = Some(release.tag);
                    }
                }
                if stop.wait_timeout(if suspended {
                    SUSPENDED_RETRY_INTERVAL
                } else {
                    CHECK_INTERVAL
                }) {
                    return;
                }
            }
        });
    if let Ok(handle) = spawned
        && let Ok(mut slot) = UPDATE_WATCH_JOIN.lock()
    {
        *slot = Some(handle);
    }
}

#[cfg(not(feature = "store"))]
fn startup_failed_for_digest(target: &Path, digest: &str) -> bool {
    use std::io::Read;

    let mut marker = target.as_os_str().to_os_string();
    marker.push(".update-failed");
    let file = match fs::File::open(PathBuf::from(marker)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let mut recorded = Vec::new();
    if file.take(65).read_to_end(&mut recorded).is_err() {
        return true;
    }
    recorded.eq_ignore_ascii_case(digest.as_bytes())
}

#[cfg(all(test, not(feature = "store")))]
mod startup_failure_tests {
    use super::{acquire_update_lock, should_check_for_update, startup_failed_for_digest};

    #[test]
    fn update_checks_skip_while_offline() {
        assert!(should_check_for_update(true, false));
        assert!(!should_check_for_update(true, true));
        assert!(!should_check_for_update(false, false));
        assert!(!should_check_for_update(false, true));
    }

    #[cfg(windows)]
    #[test]
    fn download_lock_is_exclusive_until_released() {
        let target =
            std::env::temp_dir().join(format!("opentaskbar-lock-test-{}", std::process::id()));
        let held = acquire_update_lock(&target).expect("first acquisition");
        assert!(acquire_update_lock(&target).is_none());
        drop(held);
        assert!(acquire_update_lock(&target).is_some());
    }

    #[test]
    fn only_the_recorded_payload_is_paused() -> std::io::Result<()> {
        let directory = std::env::temp_dir().join(format!(
            "opentaskbar-startup-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(std::io::Error::other)?
                .as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        let target = directory.join("OpenTaskbar.exe");
        let marker = directory.join("OpenTaskbar.exe.update-failed");
        assert!(!startup_failed_for_digest(&target, "abc"));
        std::fs::write(&marker, b"ABC")?;
        assert!(startup_failed_for_digest(&target, "abc"));
        assert!(!startup_failed_for_digest(&target, "def"));
        std::fs::remove_file(marker)?;
        std::fs::remove_dir(directory)
    }
}

#[cfg(feature = "store")]
fn apply_update(
    _release: &DetailedRelease,
    _force_elevation: bool,
    _automatic: bool,
) -> UpdateOutcome {
    UpdateOutcome::failure("UpdateFailed", None)
}

#[cfg(not(feature = "store"))]
fn apply_update(
    release: &DetailedRelease,
    force_elevation: bool,
    automatic: bool,
) -> UpdateOutcome {
    if !supports_in_app_updates() {
        return UpdateOutcome::failure("UpdateFailed", None);
    }
    let Some(target) = get_executable_path() else {
        return UpdateOutcome::failure("ErrorUpdatePath", None);
    };
    let Some(update_lock) = acquire_update_lock(&target) else {
        return UpdateOutcome::failure("UpdateFailed", None);
    };
    let unresolved = match transaction::read(&target) {
        Ok(Some(record)) => !record.phase.terminal(),
        Ok(None) => false,
        Err(_) => true,
    };
    if unresolved {
        opentaskbar_core::log::warn("Update paused because an earlier transaction is unresolved.");
        return UpdateOutcome::failure("UpdateFailed", None);
    }
    let Some(url) = release.download_url.as_deref() else {
        #[cfg(windows)]
        if !automatic {
            let page = super::win32_helpers::wide(RELEASES_PAGE);
            // SAFETY: the URL is a NUL-terminated HTTPS constant. The shell opens it as a URL.
            unsafe {
                windows_sys::Win32::UI::Shell::ShellExecuteW(
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    page.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1, // SW_SHOWNORMAL
                );
            }
        }
        return UpdateOutcome::failure("ErrorUpdateBinaryMissing", None);
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x86",
        _ => return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None),
    };
    let Some(asset_url) =
        transport::initial_url(url, &release.tag, release.version, Version::current(), arch)
    else {
        return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None);
    };
    if !is_valid_sha256_digest(release.sha256.as_deref()) {
        return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None);
    }
    if automatic
        && let Some(digest) = release.sha256.as_deref()
        && digest
            .get(7..)
            .is_some_and(|hex| startup_failed_for_digest(&target, hex))
    {
        opentaskbar_core::log::warn("Automatic update paused after a failed startup verification.");
        return UpdateOutcome::failure("UpdateFailed", None);
    }

    struct Staging {
        directory: PathBuf,
        record: transaction::Transaction,
        handed_off: bool,
        _lease: std::fs::File,
    }
    impl Drop for Staging {
        fn drop(&mut self) {
            if self.handed_off {
                return;
            }
            self.record.error = match self.record.phase {
                transaction::Phase::Downloading => "download_failed",
                transaction::Phase::Verifying => "verification_failed",
                _ => "installation_failed",
            }
            .into();
            self.record.phase = transaction::Phase::Failed;
            self.record.result = "failure".into();
            if let Err(error) =
                transaction::persist(&self.directory.join("payload.exe"), &self.record)
            {
                opentaskbar_core::log::warn(format!("Could not record failed update: {error}"));
            }
            let _ = fs::remove_file(self.directory.join("payload.exe"));
            let _ = fs::remove_file(self.directory.join("OpenTaskbarUpdater.exe"));
        }
    }
    let Ok(previous_sha256) = transaction::executable_digest(&target) else {
        return UpdateOutcome::failure("ErrorUpdatePath", None);
    };
    let Some(helper_sha256) = embedded_updater_digest() else {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    };
    cleanup_stale_update_dirs();
    let Ok(directory) = create_update_dir() else {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    };
    let Ok(lease) = staging_lease(&directory) else {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    };
    let Some(id) = directory
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("OpenTaskbar-update-"))
    else {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    };
    let mut staging = Staging {
        record: transaction::Transaction {
            phase: transaction::Phase::Downloading,
            id: id.into(),
            current: CURRENT_VERSION.into(),
            target: release.version.to_string(),
            result: "pending".into(),
            error: "none".into(),
            backup_pid: std::process::id(),
            sha256: release
                .sha256
                .as_deref()
                .and_then(|value| value.get(7..))
                .unwrap_or_default()
                .into(),
            previous_sha256,
            helper_sha256,
        },
        directory,
        handed_off: false,
        _lease: lease,
    };
    let staging_target = staging.directory.join("payload.exe");
    if transaction::persist(&staging_target, &staging.record).is_err() {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    }

    let (status, bytes) = match http_get_detailed(asset_url, release.size) {
        Ok(result) => result,
        Err(_) => return UpdateOutcome::failure("ErrorUpdateFailed", None),
    };
    if !(200..300).contains(&status) {
        return UpdateOutcome::failure("ErrorUpdateHttp", Some(i32::from(status)));
    }
    staging.record.phase = transaction::Phase::Verifying;
    if transaction::persist(&staging_target, &staging.record).is_err() {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    }
    if bytes.len() < 1_000_000 {
        return UpdateOutcome::failure("ErrorUpdateSizeInvalid", None);
    }
    if release
        .size
        .is_some_and(|expected| expected > 0 && bytes.len() as i64 != expected)
    {
        return UpdateOutcome::failure("ErrorUpdateSizeMismatch", None);
    }
    if bytes.len() < 2 || bytes[0] != b'M' || bytes[1] != b'Z' {
        return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None);
    }
    let Some(expected) = release.sha256.as_deref().and_then(|value| value.get(7..)) else {
        return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None);
    };
    let expected_bytes = (0..expected.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&expected[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>();
    if expected_bytes
        .map(|expected| !constant_time_eq(&sha256(&bytes), &expected))
        .unwrap_or(true)
    {
        return UpdateOutcome::failure("ErrorUpdateExecutableInvalid", None);
    }

    // Opting out while the download was in progress must also cancel the install.
    if automatic
        && !opentaskbar_core::settings::try_load_from(&opentaskbar_core::paths::settings_path())
            .is_ok_and(|settings| settings.check_updates && settings.auto_update)
    {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    }
    staging.record.phase = transaction::Phase::AwaitingShutdown;
    if transaction::persist(&staging_target, &staging.record).is_err() {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    }
    if !stage_and_launch_updater(
        &bytes,
        &target,
        &staging.directory,
        &staging.record,
        force_elevation,
        update_lock,
    ) {
        return UpdateOutcome::failure("ErrorUpdateFailed", None);
    }
    staging.handed_off = true;
    UpdateOutcome {
        handoff_started: true,
        error_key: None,
        http_status: None,
    }
}

pub fn is_valid_sha256_digest(digest: Option<&str>) -> bool {
    match digest {
        Some(value) => {
            value.len() == 71
                && value
                    .get(..7)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sha256:"))
                && value
                    .get(7..)
                    .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        }
        None => false,
    }
}

/// Rejects control characters, quotes and newlines in batch paths (`EscapeBatchValue`).
#[cfg(not(feature = "store"))]
#[cfg(test)]
fn version_parts(text: &str) -> Option<[u64; 4]> {
    let clean = text.trim().trim_start_matches(['v', 'V']);
    let clean = clean.split(['-', '+']).next().unwrap_or(clean);
    // Match `Version::parse`: more than four components is not a valid release.
    if clean.split('.').count() > 4 {
        return None;
    }
    let mut parts = [0u64; 4];
    for (index, part) in clean.split('.').take(4).enumerate() {
        parts[index] = part.parse().ok()?;
    }
    Some(parts)
}

#[cfg(test)]
fn valid_digest(digest: Option<&str>) -> bool {
    is_valid_sha256_digest(digest)
}

#[cfg(not(feature = "store"))]
#[allow(dead_code)]
fn escape_batch(value: &str) -> Result<String, &'static str> {
    escape_batch_value(value).map_err(|_| "ErrorUpdatePath")
}

pub fn escape_batch_value(value: &str) -> Result<String, &'static str> {
    if value.trim().is_empty() {
        return Err("Updater path must not be empty.");
    }
    if value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\r' | '\n' | '"' | '\0'))
    {
        return Err("Updater path contains unsupported control or quote characters.");
    }
    Ok(value.replace('%', "%%"))
}

/// `GenerateUpdaterScript`: no BOM (a BOM corrupts `@echo off` on line 1).
#[cfg(not(feature = "store"))]
pub fn generate_updater_script(temp_exe: &Path, target_exe: &Path) -> Result<String, &'static str> {
    let src = escape_batch_value(temp_exe.to_string_lossy().as_ref())?;
    let dst = escape_batch_value(target_exe.to_string_lossy().as_ref())?;
    Ok([
        "@echo off",
        "chcp 65001 >nul",
        &format!("set \"SRC={src}\""),
        &format!("set \"DST={dst}\""),
        "set ATTEMPTS=0",
        ":wait_loop",
        "timeout /t 1 /nobreak >nul",
        "copy /y \"%SRC%\" \"%DST%\" >nul 2>&1",
        "if not errorlevel 1 if exist \"%DST%\" goto launch",
        "set /a ATTEMPTS+=1",
        "if %ATTEMPTS% lss 30 goto wait_loop",
        "goto cleanup",
        "",
        ":launch",
        "del /f /q \"%SRC%\" >nul 2>&1",
        "start \"\" \"%DST%\"",
        "",
        ":cleanup",
        "del /f /q \"%~f0\" >nul 2>&1",
        "",
    ]
    .join("\r\n"))
}

/// Writes the batch script as plain UTF-8 bytes (no BOM: a BOM breaks `@echo off` on line 1).
#[cfg(not(feature = "store"))]
pub fn write_updater_script(
    path: &Path,
    temp_exe: &Path,
    target_exe: &Path,
) -> Result<(), &'static str> {
    let script = generate_updater_script(temp_exe, target_exe)?;
    fs::write(path, script).map_err(|_| "ErrorUpdateFailed")
}

#[cfg(all(windows, not(feature = "store")))]
fn is_safe_regular_file(file: &fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_TYPE_DISK, GetFileInformationByHandle, GetFileType,
    };

    let handle = file.as_raw_handle();
    // SAFETY: `file` owns a live Windows file handle.
    unsafe {
        if GetFileType(handle) != FILE_TYPE_DISK {
            return false;
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        GetFileInformationByHandle(handle, &mut info) != 0
            && (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY))
                == 0
            && info.nNumberOfLinks == 1
    }
}

#[cfg(all(windows, not(feature = "store")))]
fn no_reparse_ancestors(path: &Path) -> bool {
    let mut current = PathBuf::new();
    let Some(parent) = path.parent() else {
        return false;
    };
    for component in parent.components() {
        current.push(component);
        let Ok(metadata) = fs::symlink_metadata(&current) else {
            return false;
        };
        if is_reparse_point(&metadata) || !metadata.is_dir() {
            return false;
        }
    }
    true
}

#[cfg(all(windows, not(feature = "store")))]
fn system32_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = vec![0u16; 260];
    // SAFETY: buffer is writable for buffer.len() UTF-16 code units.
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if len == 0 {
        return None;
    }
    if (len as usize) > buffer.len() {
        buffer.resize(len as usize, 0);
        // SAFETY: resized buffer fits the required length.
        let len2 = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
        if len2 == 0 || (len2 as usize) > buffer.len() {
            return None;
        }
        buffer.truncate(len2 as usize);
    } else {
        buffer.truncate(len as usize);
    }
    Some(PathBuf::from(OsString::from_wide(&buffer)))
}

#[cfg(all(windows, not(feature = "store")))]
fn is_directory_writable(dir: &Path, nonce: &str) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join(format!(".opentaskbar-update-{nonce}.tmp")))
        .is_ok()
}

#[cfg(all(windows, not(feature = "store")))]
const UPDATER_BYTES: &[u8] = include_bytes!(env!("OT_UPDATER_EXE"));

#[cfg(all(windows, not(feature = "store")))]
fn staging_lease(directory: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory.join(".active"))
}

#[cfg(all(not(windows), not(feature = "store")))]
fn staging_lease(_: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Windows update staging required",
    ))
}

#[cfg(all(windows, not(feature = "store")))]
fn embedded_updater_digest() -> Option<String> {
    Some(transaction::hex_digest(&Sha256::digest(UPDATER_BYTES)))
}

#[cfg(all(not(windows), not(feature = "store")))]
fn embedded_updater_digest() -> Option<String> {
    None
}

#[cfg(all(windows, not(feature = "store")))]
fn create_update_dir() -> std::io::Result<PathBuf> {
    // SAFETY: CoCreateGuid has no preconditions and does not require a COM apartment.
    let nonce =
        unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(std::io::Error::other)?;
    let dir = std::env::temp_dir().join(format!("OpenTaskbar-update-{:032x}", nonce.to_u128()));
    fs::create_dir(&dir)?;
    Ok(dir)
}

#[cfg(all(windows, not(feature = "store")))]
fn write_new_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(all(windows, not(feature = "store")))]
fn stage_and_launch_updater(
    bytes: &[u8],
    target: &Path,
    directory: &Path,
    record: &transaction::Transaction,
    force_elevation: bool,
    update_lock: UpdateLock,
) -> bool {
    let updater_exe = directory.join("OpenTaskbarUpdater.exe");
    let payload = directory.join("payload.exe");
    write_new_file(&payload, bytes).is_ok()
        && write_new_file(&updater_exe, UPDATER_BYTES).is_ok()
        && launch_updater(
            &updater_exe,
            &payload,
            target,
            record,
            force_elevation,
            update_lock,
        )
}

#[cfg(all(not(windows), not(feature = "store")))]
fn stage_and_launch_updater(
    _: &[u8],
    _: &Path,
    _: &Path,
    _: &transaction::Transaction,
    _: bool,
    _: UpdateLock,
) -> bool {
    false
}

/// Discovers the running dock process PID (via its `OpenTaskBarDock` top-level window) so an
/// update triggered from `--settings` still closes the dock cleanly before replacing the binary.
#[cfg(all(windows, not(feature = "store")))]
fn find_dock_pid() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    let class: Vec<u16> = "OpenTaskBarDock\0".encode_utf16().collect();
    // SAFETY: null-terminated UTF-16 class name; null window title matches any title.
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return 0;
    }
    let mut pid: u32 = 0;
    // SAFETY: valid HWND returned by FindWindowW.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}

/// Builds the command-line arguments consumed by `tools/updater/updater.c`.
#[cfg(not(feature = "store"))]
pub fn build_updater_args(
    dock_pid: u32,
    settings_pid: Option<u32>,
    temp_exe: &Path,
    target_exe: &Path,
    digest: &str,
) -> Vec<OsString> {
    let mut args = Vec::with_capacity(5);
    args.push(format!("--pid={dock_pid}").into());
    if let Some(spid) = settings_pid
        && spid != 0
        && spid != dock_pid
    {
        args.push(format!("--settings-pid={spid}").into());
    }
    let mut src = OsString::from("--src=");
    src.push(temp_exe);
    args.push(src);
    let mut dst = OsString::from("--dst=");
    dst.push(target_exe);
    args.push(dst);
    args.push(format!("--sha256={digest}").into());
    args
}

#[cfg(all(windows, not(feature = "store")))]
fn updater_parameters(args: &[OsString]) -> Option<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;

    let mut params = Vec::new();
    for arg in args {
        // Every argument ends in a PID, digest digit or executable filename.
        // Reject invalid path characters before quoting for CommandLineToArgvW.
        if arg.encode_wide().any(|unit| matches!(unit, 0 | 34))
            || arg.encode_wide().last() == Some(u16::from(b'\\'))
        {
            return None;
        }
        params.push(u16::from(b'"'));
        params.extend(arg.encode_wide());
        params.extend([u16::from(b'"'), u16::from(b' ')]);
    }
    params.pop();
    params.push(0);
    Some(params)
}

#[cfg(all(windows, not(feature = "store")))]
fn launch_updater(
    updater_exe: &Path,
    temp_exe: &Path,
    target: &Path,
    record: &transaction::Transaction,
    force_elevation: bool,
    update_lock: UpdateLock,
) -> bool {
    use std::io::Read;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let Some(parent) = target.parent() else {
        return false;
    };
    let Some(nonce) = temp_exe
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
    else {
        return false;
    };
    // Keep the verified helper open without write, delete, or reparse traversal until launch.
    let Ok(helper) = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(updater_exe)
    else {
        return false;
    };
    if !is_safe_regular_file(&helper) || !no_reparse_ancestors(updater_exe) {
        return false;
    }
    let mut embedded = Vec::with_capacity(UPDATER_BYTES.len());
    if (&helper)
        .take(UPDATER_BYTES.len() as u64 + 1)
        .read_to_end(&mut embedded)
        .is_err()
        || embedded != UPDATER_BYTES
    {
        return false;
    }

    let self_pid = std::process::id();
    let dock_pid = find_dock_pid();
    let settings_pid = (self_pid != dock_pid).then_some(self_pid);
    let mut args = build_updater_args(dock_pid, settings_pid, temp_exe, target, &record.sha256);
    args.push(format!("--current-version={CURRENT_VERSION}").into());
    args.push(format!("--target-version={}", record.target).into());
    args.push(format!("--transaction-id={}", record.id).into());
    if force_elevation || !is_directory_writable(parent, nonce) {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        use windows_sys::Win32::UI::Shell::{
            SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        let verb = super::win32_helpers::wide("runas");
        let file: Vec<u16> = updater_exe
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let Some(params) = updater_parameters(&args) else {
            return false;
        };
        let system_dir = system32_dir();
        let system_dir_wide = system_dir.as_ref().map(|dir| {
            dir.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<u16>>()
        });
        // SAFETY: the structure is zero-initialized and all strings live through the call.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        if let Some(dir) = &system_dir_wide {
            info.lpDirectory = dir.as_ptr();
        }
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            opentaskbar_core::log::warn(format!(
                "Could not launch elevated updater: {}",
                std::io::Error::last_os_error()
            ));
            return false;
        }
        if info.hProcess.is_null() {
            opentaskbar_core::log::warn("Elevated updater launched without a process handle.");
            return true;
        }
        // SAFETY: ShellExecuteExW transfers ownership of this process handle.
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess.cast()) };
        let observing = std::thread::Builder::new()
            .name("opentaskbar-updater-wait".into())
            .spawn(move || {
                let _update_lock = update_lock;
                let handle = process.as_raw_handle().cast();
                let mut code = 0;
                // SAFETY: the owned process handle remains live throughout both calls.
                if unsafe { WaitForSingleObject(handle, INFINITE) } != 0
                    || unsafe { GetExitCodeProcess(handle, &mut code) } == 0
                {
                    opentaskbar_core::log::warn("Could not observe the elevated updater.");
                } else if code != 0 {
                    opentaskbar_core::log::warn(format!(
                        "Elevated updater exited with code {code}; the update was not installed."
                    ));
                }
            })
            .is_ok();
        if !observing {
            opentaskbar_core::log::warn("Could not start the elevated updater observation thread.");
        }
        true
    } else {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        let mut command = std::process::Command::new(updater_exe);
        command.args(&args).creation_flags(DETACHED_PROCESS);
        if let Some(dir) = system32_dir() {
            command.current_dir(dir);
        }
        match command.spawn() {
            Ok(mut child) => {
                // The helper is detached, but its exit code is the only
                // in-process evidence of whether the swap actually happened:
                // 0 means it installed and relaunched, 7 means the dock did
                // not exit in time. Observe it on a short-lived thread instead
                // of blocking the update worker.
                let observing = std::thread::Builder::new()
                    .name("opentaskbar-updater-wait".into())
                    .spawn(move || {
                        let _update_lock = update_lock;
                        match child.wait() {
                            Ok(status) if !status.success() => opentaskbar_core::log::warn(format!(
                                "Native updater exited with {status}; the update was not installed."
                            )),
                            Ok(_) => {}
                            Err(err) => opentaskbar_core::log::warn(format!(
                                "Could not observe the native updater: {err}"
                            )),
                        }
                    })
                    .is_ok();
                if !observing {
                    opentaskbar_core::log::warn("Could not start the updater observation thread.");
                }
                true
            }
            Err(err) => {
                opentaskbar_core::log::warn(format!("Could not launch the native updater: {err}"));
                false
            }
        }
    }
}

/// Minimal synchronous HTTPS GET via the shared WinHTTP core (status + body).
#[cfg(not(feature = "store"))]
fn http_get_detailed(
    initial: transport::AssetUrl<'_>,
    expected_size: Option<i64>,
) -> Result<(u16, Vec<u8>), &'static str> {
    let limit = expected_size
        .filter(|&size| size > 0)
        .map_or(MAX_PAYLOAD_BYTES, |size| {
            size.min(MAX_PAYLOAD_BYTES as i64) as usize
        });
    let mut cfg = http::HttpCfg::new(format!("{USER_AGENT}/{}", Version::current()));
    cfg.proxy = Proxy::Default;
    cfg.follow_redirects = false;
    let mut host = initial.host.to_owned();
    let mut path = initial.path.to_owned();
    for hop in 0..=transport::MAX_REDIRECTS {
        let mut body = Vec::new();
        let mut exceeded = false;
        let (status, location) = http::request_with_location(&cfg, &host, &path, |chunk| {
            exceeded = chunk.len() > limit.saturating_sub(body.len())
                || body.try_reserve(chunk.len()).is_err();
            if !exceeded {
                body.extend_from_slice(chunk);
            }
            !exceeded
        })
        .ok_or("WinHTTP request failed")?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == transport::MAX_REDIRECTS {
                return Err("Too many update redirects");
            }
            let location = location.as_deref().ok_or("Missing update redirect")?;
            let next = transport::redirect_url(location).ok_or("Invalid update redirect")?;
            next.host.clone_into(&mut host);
            next.path.clone_into(&mut path);
            continue;
        }
        if exceeded {
            return Err("Update response exceeded the download limit");
        }
        return Ok((status as u16, body));
    }
    Err("Too many update redirects")
}

/// SHA-256 of release bytes, used to verify GitHub asset digests.
pub fn sha256(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

#[cfg(test)]
mod parity_tests;
