//! Media widget extensions — `MediaWidget.xaml.cs` / `MediaTimeline.cs` / `LibreWolfMediaTimeline.cs` parity.
//!
//! Seek slider (`LiveEvent::Seek`), album cover (`FlyoutBlock::Image`) + tint, vertical volume
//! popover, per-app audio sessions, dynamic-island expanded `GetDetails()` payload, the real UIA
//! LibreWolf timeline reader and the `MediaTimeline` anchor state machine that rejects stale SMTC
//! echoes after a seek.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::unreadable_literal)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::ProcessStatus::EnumProcesses;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
};

use crate::Rgb;

use super::diagnostics;
use super::telemetry::{MediaSessionSnapshot, TimelineStatus};
use super::uia_raw::{self, Automation, Element, ElementArray};

/// `MediaWidget.GetDetails()` payload consumed by the island's 560px expanded panel.
#[derive(Clone, Debug, Default)]
pub struct MediaDetails {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app_name: String,
    pub position_secs: u64,
    pub duration_secs: u64,
    pub position_secs_f64: f64,
    pub duration_secs_f64: f64,
    pub can_seek: bool,
    pub timeline_status: TimelineStatus,
    pub playing: bool,
    pub cover_path: Option<String>,
    /// Decoded SMTC artwork (premultiplied BGRA); preferred over `cover_path`.
    pub cover_pixels: Option<std::sync::Arc<(u32, u32, Vec<u8>)>>,
    pub tint: Rgb,
    pub volume: u32,
    pub muted: bool,
}

/// One per-app audio session (`AppAudioSessionMatcher`). `session_id` is the stable
/// `"<pid>:<exe-stem>"` key used by the volume / mute setters.
#[derive(Clone, Debug)]
pub struct AudioAppSession {
    pub session_id: String,
    pub app_name: String,
    pub exe_path: Option<String>,
    pub volume: u32,
    pub muted: bool,
    pub icon_glyph: u16,
}

// ---------------------------------------------------------------------------
// Timeline clock parsing / range validation (production copy of the reference helpers).
// ---------------------------------------------------------------------------

/// Parses `m:ss`, `mm:ss`, `h:mm:ss` (and a plain seconds value) into seconds.
/// Returns `None` for a non-numeric field or a minute/second component >= 60.
pub fn parse_clock(label: &str) -> Option<f64> {
    let parts = label
        .trim()
        .split(':')
        .map(|part| part.trim().parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [secs] => Some(*secs as f64),
        [mins, secs] if *secs < 60 => mins
            .checked_mul(60)
            .and_then(|v| v.checked_add(*secs))
            .map(|v| v as f64),
        [hours, mins, secs] if *mins < 60 && *secs < 60 => hours
            .checked_mul(3600)
            .and_then(|v| v.checked_add(mins.checked_mul(60)?))
            .and_then(|v| v.checked_add(*secs))
            .map(|v| v as f64),
        _ => None,
    }
}

/// Inverse of `parse_clock`: `m:ss` below an hour, `h:mm:ss` otherwise.
pub fn format_clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// Splits a UIA slider label such as `"1:23 / 4:56"` into `(position, duration)` seconds.
pub fn parse_progress_label(label: &str) -> Option<(f64, f64)> {
    let (position, duration) = label.split_once('/')?;
    Some((parse_clock(position.trim())?, parse_clock(duration.trim())?))
}

/// `LibreWolfMediaTimeline.ReadRange`: a progress bar must have a zero minimum, a finite
/// positive duration and a position inside `[0, duration]`; otherwise it may be a volume slider.
pub fn read_range(minimum: f64, duration: f64, position: f64) -> Option<(f64, f64)> {
    const MAX_SECONDS: f64 = 9.0e11; // TimeSpan.MaxValue.TotalSeconds
    (minimum == 0.0
        && duration.is_finite()
        && duration > 0.0
        && duration < MAX_SECONDS
        && position.is_finite()
        && position >= 0.0
        && position <= duration)
        .then_some((position, duration))
}

/// `LibreWolfMediaTimeline.ReadClockRange`: require the displayed clock to agree with the
/// numeric range either in seconds or in milliseconds before accepting it.
pub fn read_clock_range(
    minimum: f64,
    duration: f64,
    position: f64,
    label: &str,
) -> Option<(f64, f64)> {
    let (shown_position, shown_duration) = parse_progress_label(label)?;
    if duration.floor() == shown_duration && position.floor() == shown_position {
        return read_range(minimum, duration, position);
    }
    if (duration / 1000.0).floor() == shown_duration
        && (position / 1000.0).floor() == shown_position
    {
        return read_range(minimum, duration / 1000.0, position / 1000.0);
    }
    None
}

/// Exact-origin host check. Rejects `music.youtube.com.example`, explicit ports and user info.
pub fn url_host(address: &str) -> Option<&str> {
    let rest = address.trim().strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(':') || authority.contains('@') {
        return None;
    }
    Some(authority)
}

/// `LibreWolfMediaTimeline.MatchesDocument` — only the exact YouTube Music origin may use
/// the named `progress-bar` control, and the tab title must contain the playing media title.
pub fn matches_document(address: &str, document_title: &str, media_title: &str) -> Option<bool> {
    if media_title.trim().is_empty()
        || !document_title
            .to_lowercase()
            .contains(&media_title.to_lowercase())
    {
        return None;
    }
    Some(url_host(address)? == "music.youtube.com")
}

/// Parses the UIA dump shape `host|document title|position / duration|control kind`. This is the
/// production parser formerly duplicated as a local helper in `opentaskbar-core/tests/media_timeline.rs`.
pub fn parse_uia_dump(dump: &str) -> Option<(String, f64, f64)> {
    let fields: Vec<&str> = dump.split('|').collect();
    if fields.len() < 4 || fields[0] != "music.youtube.com" {
        return None;
    }
    let title = fields[1].trim();
    let (position, duration) = parse_progress_label(fields[2])?;
    Some((title.to_owned(), position, duration))
}

/// Pure counterpart of the UIA read used by `librewolf_timeline`; kept public so the reference parity
/// tests can exercise the real production parser without a browser process.
pub fn librewolf_timeline_from_uia(
    address: &str,
    document_title: &str,
    media_title: &str,
    label: &str,
) -> Option<(f64, f64)> {
    if !matches_document(address, document_title, media_title)? {
        return None;
    }
    let (position, duration) = parse_progress_label(label)?;
    read_range(0.0, duration, position)
}

/// `progress_ratio` / `seek_position` helpers used by the seek slider.
pub fn progress_ratio(position: f64, duration: f64) -> f32 {
    if duration <= 0.0 {
        0.0
    } else {
        (position as f32 / duration as f32).clamp(0.0, 1.0)
    }
}

pub fn seek_position(ratio: f32, duration: u64) -> u64 {
    ((ratio.clamp(0.0, 1.0)) * duration as f32).round().max(0.0) as u64
}

/// Fractional-second seek target clamped to `[0.0, duration]`.
pub fn seek_position_secs(ratio: f32, duration: f64) -> f64 {
    if !duration.is_finite() || duration <= 0.0 || !ratio.is_finite() {
        return 0.0;
    }
    (f64::from(ratio.clamp(0.0, 1.0)) * duration).clamp(0.0, duration)
}

/// Provider playback rates are clamped to a safe range (`apply_rate`). Pause is represented
/// separately by `MediaTimeline::update(rate = 0.0)`.
pub fn apply_rate(rate: f64) -> f64 {
    if !rate.is_finite() {
        1.0
    } else {
        rate.clamp(0.25, 4.0)
    }
}

/// `true` when a cached sample is older than its TTL. A clock going backwards is treated as fresh.
pub fn is_stale(last_update: u64, now: u64, ttl_ms: u64) -> bool {
    now.saturating_sub(last_update) > ttl_ms
}

// ---------------------------------------------------------------------------
// Real UIA production reader (`LibreWolfMediaTimeline.Read`).
// ---------------------------------------------------------------------------

struct ComInit {
    initialized: bool,
}

impl ComInit {
    fn new() -> Self {
        // SAFETY: no out-pointer; an already-initialized (possibly MTA) thread simply skips uninit.
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self { initialized }
    }
}

impl Drop for ComInit {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: paired with the successful `CoInitializeEx` above.
            unsafe { CoUninitialize() };
        }
    }
}

fn executable_stem(value: &str) -> &str {
    diagnostics::exe_stem(value)
}

/// Returns `true` if a UTF-16 image path refers to `librewolf.exe` (or stem `librewolf`),
/// comparing in place with zero heap allocations.
fn utf16_is_librewolf(path: &[u16]) -> bool {
    let start = path
        .iter()
        .rposition(|&u| u == u16::from(b'\\') || u == u16::from(b'/'))
        .map_or(0, |idx| idx + 1);
    let base = &path[start..];
    let stem = if base.len() >= 4
        && base[base.len() - 4..]
            .iter()
            .copied()
            .zip(*b".exe")
            .all(|(u, b)| u <= 0x7f && (u as u8).eq_ignore_ascii_case(&b))
    {
        &base[..base.len() - 4]
    } else {
        base
    };
    const TARGET: &[u8] = b"librewolf";
    stem.len() == TARGET.len()
        && stem
            .iter()
            .copied()
            .zip(TARGET.iter().copied())
            .all(|(u, b)| u <= 0x7f && (u as u8).eq_ignore_ascii_case(&b))
}

/// Live LibreWolf process ids without allocating per-process path strings.
fn librewolf_processes() -> std::collections::HashSet<u32> {
    let mut pids = [0u32; 1024];
    let mut needed = 0u32;
    // SAFETY: `pids` is a live buffer; `needed` receives the required byte count.
    if unsafe {
        EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * size_of::<u32>()) as u32,
            &mut needed,
        )
    } == 0
    {
        return std::collections::HashSet::new();
    }
    let count = (needed as usize / size_of::<u32>()).min(pids.len());
    let mut out = std::collections::HashSet::new();
    let mut buffer = [0u16; 260];
    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        // SAFETY: the handle is closed below and `buffer` outlives the query.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                continue;
            }
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) != 0;
            let _ = CloseHandle(process);
            if ok && len > 0 && utf16_is_librewolf(&buffer[..len as usize]) {
                out.insert(pid);
            }
        }
    }
    out
}

struct WindowScan<'a> {
    processes: &'a std::collections::HashSet<u32>,
    windows: Vec<HWND>,
}

/// Top-level visible windows owned by LibreWolf processes.
fn librewolf_windows(processes: &std::collections::HashSet<u32>) -> Vec<HWND> {
    if processes.is_empty() {
        return Vec::new();
    }
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` points at a live `WindowScan` for the duration of `EnumWindows`.
        unsafe {
            let scan = &mut *(lparam as *mut WindowScan<'_>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if scan.processes.contains(&pid) && IsWindowVisible(hwnd) != 0 {
                scan.windows.push(hwnd);
            }
            1
        }
    }
    let mut scan = WindowScan {
        processes,
        windows: Vec::new(),
    };
    // SAFETY: the callback only reads the live `scan` and returns 1 to continue enumeration.
    unsafe {
        let _ = EnumWindows(Some(collect), &mut scan as *mut _ as LPARAM);
    }
    scan.windows
}

/// Reads the explicit window AppUserModelID (`SHGetPropertyStoreForWindow`, key `{9F4C2855-…} 5`).
unsafe fn window_app_id(hwnd: HWND) -> Option<String> {
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    // SAFETY: `hwnd` is a live top-level window from `EnumWindows`.
    unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreForWindow(windows::Win32::Foundation::HWND(hwnd)).ok()?;
        let value = store.GetValue(&key).ok()?;
        let vt = value.vt().0;
        // VT_LPWSTR / VT_BSTR are the string variants reference accepts.
        if vt != 31 && vt != 8 {
            return None;
        }
        let text = value.to_string();
        (!text.trim().is_empty()).then_some(text)
    }
}

fn source_matches_window(source_app_id: &str, app_id: Option<&str>, process_stem: &str) -> bool {
    let source = source_app_id.trim();
    if source.is_empty() {
        return true;
    }
    if app_id.is_some_and(|id| id.eq_ignore_ascii_case(source)) {
        return true;
    }
    // LibreWolf publishes its executable name as the SMTC source on some builds.
    let stem = executable_stem(source);
    process_stem.eq_ignore_ascii_case(stem) || process_stem.eq_ignore_ascii_case(source)
}

fn uia_control_timeline(element: &Element, is_youtube_music: bool) -> Option<(f64, f64)> {
    let (minimum, duration, position) = element.range_value()?;
    if is_youtube_music {
        return read_range(minimum, duration, position);
    }
    // A generic slider can also be a volume control: require a clock label agreeing with the range.
    let label = element.value_text()?;
    read_clock_range(minimum, duration, position, &label)
}

/// Reads the real progress bar of the LibreWolf window whose app id matches `source_app_id`.
/// Returns `None` when `source_app_id` is not LibreWolf or no unambiguous player is found.
pub fn librewolf_timeline(source_app_id: &str, title: &str) -> Option<(f64, f64)> {
    if title.trim().is_empty() || !crate::telemetry::is_librewolf_source(source_app_id) {
        return None;
    }
    // Enumerate processes and windows before creating the COM UIA automation object so
    // absent LibreWolf sessions pay zero `CoCreateInstance(&CUIAutomation)` cost.
    let processes = librewolf_processes();
    let windows = librewolf_windows(&processes);
    if windows.is_empty() {
        return None;
    }
    let _com = ComInit::new();
    let uia = Automation::new()?;
    let document_condition = uia.property_condition_i32(
        uia_raw::UIA_CONTROL_TYPE_PROPERTY_ID,
        uia_raw::UIA_DOCUMENT_CONTROL_TYPE_ID,
    )?;
    let mut result: Option<(f64, f64)> = None;

    for hwnd in windows {
        // SAFETY: `hwnd` is live for the duration of this iteration.
        let app_id = unsafe { window_app_id(hwnd) };
        if !source_matches_window(source_app_id, app_id.as_deref(), "librewolf") {
            continue;
        }
        let Some(root_com) = uia.element_from_handle(hwnd) else {
            continue;
        };
        let root = Element::from_com(root_com);
        let Some(documents_com) =
            root.find_all(uia_raw::TREE_SCOPE_DESCENDANTS, &document_condition)
        else {
            continue;
        };
        let Some(documents) = ElementArray::from_com(documents_com).elements() else {
            continue;
        };
        for document in documents {
            let address = document.value_text().unwrap_or_default();
            let document_title = document.current_name().unwrap_or_default();
            let Some(is_youtube_music) = matches_document(&address, &document_title, title) else {
                continue;
            };
            let found = find_controls(&uia, &document, is_youtube_music);
            if let Some(timeline) = found {
                if result.is_some() {
                    return None; // Ambiguous: the same title in multiple tabs/players.
                }
                result = Some(timeline);
            }
        }
    }
    result
}

/// Searches one document for progress controls. YouTube Music uses the named `progress-bar`;
/// generic documents use `Slider` controls whose value label must agree with the numeric range.
fn find_controls(
    uia: &Automation,
    document: &Element,
    is_youtube_music: bool,
) -> Option<(f64, f64)> {
    let condition = if is_youtube_music {
        uia.property_condition_text(uia_raw::UIA_AUTOMATION_ID_PROPERTY_ID, "progress-bar")?
    } else {
        uia.property_condition_i32(
            uia_raw::UIA_CONTROL_TYPE_PROPERTY_ID,
            uia_raw::UIA_SLIDER_CONTROL_TYPE_ID,
        )?
    };
    let controls_com = document.find_all(uia_raw::TREE_SCOPE_DESCENDANTS, &condition)?;
    let controls = ElementArray::from_com(controls_com).elements()?;
    let mut found = None;
    for control in controls {
        if let Some(timeline) = uia_control_timeline(&control, is_youtube_music) {
            if found.is_some() {
                return None; // Ambiguous within a document as well.
            }
            found = Some(timeline);
        }
    }
    found
}

// ---------------------------------------------------------------------------
// MediaTimeline state machine (`Widgets/MediaTimeline.cs`).
// ---------------------------------------------------------------------------

/// How long a confirmed seek suppresses a stale SMTC echo of the old position.
pub const SEEK_HOLD_SECS: f64 = 1.5;
/// A reported position farther than this from the confirmed estimate is considered stale.
pub const SEEK_STALE_TOLERANCE_SECS: f64 = 2.0;

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineSample {
    /// Title/artist identity: a different item must be accepted even during a seek hold.
    pub identity: String,
    pub start_secs: f64,
    pub end_secs: f64,
    pub position_secs: f64,
    /// Monotonic seconds on the `WidgetRuntime` clock; `None` means an unstamped (1601) provider.
    pub updated_at: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct MediaTimeline {
    sample: Option<TimelineSample>,
    anchor_position: f64,
    anchor_timestamp: f64,
    rate: f64,
    seek_hold_until: Option<f64>,
    /// While `true` the user owns the slider: provider samples may not re-anchor the
    /// displayed position. Transport/rate changes are still applied.
    drag_hold: bool,
    /// Last stale position rejected during a seek hold. Keeping this separate
    /// from `sample` prevents the stale echo from becoming the new comparison
    /// baseline (which could extend the hold or swallow real progress).
    last_rejected_position: Option<f64>,
}

impl MediaTimeline {
    pub fn duration(&self) -> f64 {
        self.sample
            .as_ref()
            .map_or(0.0, |s| (s.end_secs - s.start_secs).max(0.0))
    }

    /// Returns `true` when this timeline's anchored sample belongs to `identity`.
    pub fn matches_identity(&self, identity: &str) -> bool {
        self.sample
            .as_ref()
            .is_some_and(|sample| sample.identity == identity)
    }

    /// Linear extrapolation from the last anchored sample, clamped to the item duration.
    pub fn position_at(&self, timestamp: f64) -> f64 {
        let elapsed = timestamp - self.anchor_timestamp;
        let advance = if elapsed.is_finite() && self.rate.is_finite() && elapsed > 0.0 {
            elapsed * self.rate
        } else {
            0.0
        };
        (self.anchor_position + advance).clamp(0.0, self.duration())
    }

    pub fn reset(&mut self) {
        self.sample = None;
        self.anchor_position = 0.0;
        self.anchor_timestamp = 0.0;
        self.rate = 0.0;
        self.seek_hold_until = None;
        self.drag_hold = false;
        self.last_rejected_position = None;
    }

    /// Applies an SMTC sample. A repeated sample does not restart the clock; a rate change freezes
    /// the position at that instant (so paused time is not counted); an unavailable timeline
    /// (`end <= start`, i.e. duration 0) clears both position and duration.
    pub fn update(&mut self, sample: TimelineSample, rate: f64, now_secs: f64, timestamp: f64) {
        if sample.end_secs <= sample.start_secs {
            self.reset();
            return;
        }
        let rate = if rate == 0.0 {
            0.0
        } else if rate.is_finite() && rate > 0.0 {
            apply_rate(rate)
        } else {
            1.0
        };

        let same_item = self.sample.as_ref().is_some_and(|prev| {
            prev.identity == sample.identity && (prev.end_secs - sample.end_secs).abs() < 1e-6
        });

        if self.drag_hold {
            if same_item || self.sample.is_none() {
                self.apply_drag_hold(sample, rate, timestamp);
                return;
            }
            // A different track/session means the drag no longer refers to this timeline;
            // drop the drag hold and fall through to anchor the new track cleanly.
            self.drag_hold = false;
            self.seek_hold_until = None;
            self.last_rejected_position = None;
        }

        if !same_item {
            // A track or player switch must immediately clear any seek-hold window from the
            // previous track so a seek on Track A never freezes Track B's timeline.
            self.seek_hold_until = None;
            self.last_rejected_position = None;
        }

        // Out-of-order sample (a provider timestamp that is not newer than the stored one) reporting an
        // earlier position must not rewind the timeline, while still applying Play/Pause or rate
        // changes. The anchor is kept when it already sits ahead of that stale position: the seek
        // hold may have accepted the newer sample and this catch-all must not undo it. An unstamped
        // provider cannot prove ordering and stays authoritative.
        if same_item
            && let Some(prev_sample) = self.sample.as_ref()
            && let Some(next_updated) = sample.updated_at
            && prev_sample
                .updated_at
                .is_some_and(|prev| next_updated <= prev + 1e-6)
            && sample.position_secs + 1e-6 < prev_sample.position_secs
        {
            let anchor_ahead =
                self.anchor_position > sample.position_secs + SEEK_STALE_TOLERANCE_SECS;
            if !self.rate.eq(&rate) && !anchor_ahead {
                self.anchor_position = self.position_at(timestamp);
                self.anchor_timestamp = timestamp;
                self.rate = rate;
            }
            return;
        }

        // Seek confirmation hold: a stale SMTC echo still reports the pre-seek position. Keep the
        // confirmed anchor, but still apply Play/Pause or playback-rate changes so transport state
        // never stalls during the hold window.
        if let Some(until) = self.seek_hold_until {
            if timestamp < until && same_item {
                let expected = self.position_at(timestamp);
                if (sample.position_secs - expected).abs() > SEEK_STALE_TOLERANCE_SECS {
                    self.last_rejected_position = Some(sample.position_secs);
                    if !self.rate.eq(&rate) {
                        self.anchor_position = expected;
                        self.anchor_timestamp = timestamp;
                        self.rate = rate;
                    }
                    return;
                }
            }
            self.last_rejected_position = None;
            self.seek_hold_until = None;
        }

        let same = self.sample.as_ref() == Some(&sample);
        if !same {
            let duration = (sample.end_secs - sample.start_secs).max(0.0);
            let reported = (sample.position_secs - sample.start_secs).clamp(0.0, duration);
            // When resuming from Pause, Spotify/Deezer/Chromium often emit `Playing` before
            // bumping `LastUpdatedTime`; extrapolating from a pre-pause timestamp would jump
            // forward by the entire paused interval.
            let stale_resume_stamp = same_item
                && self.rate == 0.0
                && rate > 0.0
                && sample
                    .updated_at
                    .is_some_and(|at| at <= self.anchor_timestamp + 1e-6);
            let age = if stale_resume_stamp {
                -1.0
            } else {
                sample.updated_at.map_or(-1.0, |at| now_secs - at)
            };
            let advance = age * rate;
            let mut anchor = reported;
            // Unstamped (1601) and stale/future provider clocks must not jump to the end.
            if sample.updated_at.is_some()
                && age >= 0.0
                && advance.is_finite()
                && advance <= duration - reported
            {
                anchor += advance;
            }
            self.anchor_position = anchor.clamp(0.0, duration);
            self.sample = Some(sample);
        } else if !self.rate.eq(&rate) {
            self.anchor_position = self.position_at(timestamp);
        } else {
            return;
        }
        self.anchor_timestamp = timestamp;
        self.rate = rate;
    }

    /// `ConfirmSeek`: anchors the new position immediately so a repeated old sample cannot
    /// rewind it, and opens a short hold window for the provider to catch up.
    pub fn confirm_seek(&mut self, seconds: f64, timestamp: f64) {
        self.anchor_position = seconds.clamp(0.0, self.duration());
        self.anchor_timestamp = timestamp;
        self.seek_hold_until = Some(timestamp + SEEK_HOLD_SECS);
        self.last_rejected_position = None;
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Starts a drag hold at the user's current position. Until [`Self::end_drag_hold`] the
    /// provider cannot move the displayed position; anchoring here also lets the seek-confirmation
    /// logic judge the post-release echo against the released position instead of the pre-drag
    /// one (a stale provider sample would otherwise rewind the slider after the drag).
    pub fn begin_drag_hold(&mut self, seconds: f64, timestamp: f64) {
        self.anchor_position = seconds.clamp(0.0, self.duration());
        self.anchor_timestamp = timestamp;
        self.seek_hold_until = None;
        self.last_rejected_position = None;
        self.drag_hold = true;
    }

    /// Ends the drag hold; the next sample re-anchors from the provider again.
    pub fn end_drag_hold(&mut self) {
        self.drag_hold = false;
    }

    pub fn drag_hold(&self) -> bool {
        self.drag_hold
    }

    /// While the user drags, a provider sample must not re-anchor the displayed position
    /// (that is what made the thumb jump back under the pointer). Transport and playback-rate
    /// changes are still honoured so pausing mid-drag freezes the extrapolated clock.
    fn apply_drag_hold(&mut self, sample: TimelineSample, rate: f64, timestamp: f64) {
        // Keep the held anchor; only refresh identity metadata and transport state.
        self.sample = Some(sample);
        if !self.rate.eq(&rate) {
            self.anchor_position = self.position_at(timestamp);
            self.anchor_timestamp = timestamp;
            self.rate = rate;
        }
    }
}

/// Free-function spelling of the contract API (`media_ext::confirm_seek`).
pub fn confirm_seek(timeline: &mut MediaTimeline, seconds: f64, timestamp_secs: f64) {
    timeline.confirm_seek(seconds, timestamp_secs);
}

/// Converts the SMTC snapshot into a `TimelineSample` on a monotonic `WidgetRuntime` clock.
pub fn timeline_from_snapshot(snap: &MediaSessionSnapshot, epoch: Instant) -> TimelineSample {
    // Preserve tracks that started playing before `epoch` as a negative offset rather
    // than discarding `updated_at` (which would disable LastUpdatedTime extrapolation).
    let updated_at = snap.timeline_updated_at.map(|at| {
        if let Some(after) = at.checked_duration_since(epoch) {
            after.as_secs_f64()
        } else {
            -epoch.saturating_duration_since(at).as_secs_f64()
        }
    });
    let end_secs = if snap.timeline_status.is_ready()
        || (snap.timeline_status == TimelineStatus::Unknown
            && snap.effective_duration_secs_f64() > 0.0)
    {
        snap.effective_duration_secs_f64()
    } else {
        0.0
    };
    TimelineSample {
        identity: snap.session_identity(),
        start_secs: 0.0,
        end_secs,
        position_secs: snap.effective_position_secs_f64(),
        updated_at,
    }
}

/// Fractional-second playback position used by visual progress bars and synced lyrics.
/// Only extrapolates when `timeline` matches the current snapshot's session identity.
pub fn displayed_position_secs_f64(
    timeline: &MediaTimeline,
    snap: &MediaSessionSnapshot,
    now_secs: f64,
) -> f64 {
    if timeline.duration() > 0.0 && timeline.matches_identity(&snap.session_identity()) {
        timeline.position_at(now_secs)
    } else {
        snap.effective_position_secs_f64()
    }
}

/// Pointer-owned seek position while the user drags the media timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaDrag {
    /// Track/session identity the drag belongs to; a session change clears the drag.
    pub identity_hash: u64,
    /// Pointer ratio in `0.0..=1.0`.
    pub ratio: f32,
    /// Position derived from `ratio` and the drag-start duration.
    pub position_secs: f64,
    /// Duration captured at drag start so the seek target is independent of provider churn.
    pub duration_secs: f64,
    pub started: Instant,
}

impl MediaDrag {
    /// Clamps a pointer ratio to the captured duration and starts a drag for `identity`.
    pub fn new(ratio: f32, duration_secs: f64, identity: &str) -> Self {
        let mut drag = Self {
            identity_hash: media_identity_hash(identity),
            ratio: 0.0,
            position_secs: 0.0,
            duration_secs: duration_secs.max(0.0),
            started: Instant::now(),
        };
        drag.update(ratio);
        drag
    }

    /// Applies a new pointer ratio, recomputing the owned position.
    pub fn update(&mut self, ratio: f32) {
        self.ratio = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.position_secs = seek_position_secs(self.ratio, self.duration_secs);
    }

    pub fn matches(&self, identity: &str) -> bool {
        self.identity_hash == media_identity_hash(identity)
    }
}

/// Stable (collision-resistant enough for session identity) 64-bit hash of a media identity.
pub fn media_identity_hash(identity: &str) -> u64 {
    // FNV-1a: allocation-free, no hasher state in the runtime struct.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in identity.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Fractional position the UI must show: the pointer-owned drag position while dragging,
/// otherwise the extrapolated playback position. Clamped to the drag-start duration.
pub fn displayed_position_with_drag(
    timeline: &MediaTimeline,
    snap: &MediaSessionSnapshot,
    drag: Option<&MediaDrag>,
    now_secs: f64,
) -> f64 {
    if let Some(drag) = drag
        && drag.matches(&snap.session_identity())
    {
        return drag.position_secs.clamp(0.0, drag.duration_secs);
    }
    displayed_position_secs_f64(timeline, snap, now_secs)
}

// ---------------------------------------------------------------------------
// Flyout / cover / volume helpers.
// ---------------------------------------------------------------------------

/// Resolves the SMTC `SourceAppUserModelId` to a real WASAPI app session (reference
/// `AppAudioSessionMatcher.Select`). Returns the display name of the best AUMID/executable match.
pub fn match_aumid_app_name(source_id: &str) -> Option<String> {
    if source_id.trim().is_empty() {
        return None;
    }
    opentaskbar_platform::core_audio::find_app_session(
        &opentaskbar_platform::core_audio::list_app_sessions(),
        source_id,
    )
    .map(|session| session.name)
}

/// Builds the island expanded details payload from the SMTC snapshot + current audio state.
pub fn get_details(snap: &MediaSessionSnapshot, volume: u32, muted: bool) -> MediaDetails {
    let cover_path = find_cover_art(&snap.title, &snap.artist);
    let tint = snap
        .cover_pixels
        .as_deref()
        .and_then(|(w, h, px)| super::media_ambient::extract_ambient_palette(*w, *h, px))
        .map(|p| p.accent)
        .or_else(|| cover_path.as_deref().map(tint_from_path))
        .unwrap_or((0x9f, 0x9f, 0xf2));
    let app_name = if snap.source_app_id.trim().is_empty() {
        String::new()
    } else {
        match_aumid_app_name(&snap.source_app_id)
            .unwrap_or_else(|| friendly_source_app_name(&snap.source_app_id))
    };
    MediaDetails {
        title: snap.title.clone(),
        artist: snap.artist.clone(),
        album: String::new(),
        app_name,
        position_secs: snap.position_secs,
        duration_secs: snap.duration_secs,
        position_secs_f64: snap.effective_position_secs_f64(),
        duration_secs_f64: snap.effective_duration_secs_f64(),
        can_seek: snap.can_seek,
        timeline_status: snap.timeline_status,
        playing: snap.playing,
        cover_path,
        cover_pixels: snap.cover_pixels.clone(),
        tint,
        volume,
        muted,
    }
}

/// `MediaWidget`缓存 album art under `%LOCALAPPDATA%\OpenTaskbar\Art` as
/// `<artist>-<title>.jpg` (sanitized). Returns the first existing cached image.
fn art_dir() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join("Art")
}

/// How long a cover-art lookup may be reused. Art files can appear after the track
/// starts (the player or our downloader writes them later), so misses expire too.
const COVER_ART_CACHE_TTL: Duration = Duration::from_secs(5);

/// Last cover-art lookup, keyed by the exact `(title, artist)` pair that determines the
/// candidate paths. One entry is enough: every media surface reads the same session
/// snapshot. A track change misses on the key, so no stale image is ever served.
struct CoverArtLookup {
    title: String,
    artist: String,
    checked: Instant,
    path: Option<String>,
}

static COVER_ART_LOOKUP: OnceLock<Mutex<Option<CoverArtLookup>>> = OnceLock::new();

fn cover_art_cached_at(
    cache: &Mutex<Option<CoverArtLookup>>,
    now: Instant,
    title: &str,
    artist: &str,
    probe: impl FnOnce() -> Option<String>,
) -> Option<String> {
    {
        let slot = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = slot.as_ref()
            && entry.title == title
            && entry.artist == artist
            && now.saturating_duration_since(entry.checked) < COVER_ART_CACHE_TTL
        {
            return entry.path.clone();
        }
    }
    let path = probe();
    *cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CoverArtLookup {
        title: title.to_owned(),
        artist: artist.to_owned(),
        checked: now,
        path: path.clone(),
    });
    path
}

/// Drops the cached cover-art lookup (media source released / track cleared).
pub fn clear_cover_art_cache() {
    if let Some(cache) = COVER_ART_LOOKUP.get() {
        *cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

pub fn find_cover_art(title: &str, artist: &str) -> Option<String> {
    let cache = COVER_ART_LOOKUP.get_or_init(|| Mutex::new(None));
    cover_art_cached_at(cache, Instant::now(), title, artist, || {
        find_cover_art_uncached(title, artist)
    })
}

fn find_cover_art_uncached(title: &str, artist: &str) -> Option<String> {
    let stem = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect()
    };
    let dir = art_dir();
    for name in [
        format!("-{}-{}.jpg", stem(artist), stem(title)),
        format!("{}.jpg", stem(title)),
    ] {
        let path = dir.join(name.trim_start_matches('-'));
        if path.is_file() {
            return Some(path.to_string_lossy().into_owned());
        }
    }
    None
}

/// Deterministic accent extracted from a cover path — reference uses the dominant pixel, which requires
/// a decoder we cannot call here; hashing gives a stable, tinted fallback.
pub fn tint_from_path(path: &str) -> Rgb {
    let mut h: u32 = 2166136261;
    for b in path.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    let r = ((h >> 16) & 0xff) as u8;
    let g = ((h >> 8) & 0xff) as u8;
    let b = (h & 0xff) as u8;
    // Lift dark values so the tint stays visible on both light and dark surfaces.
    (r.max(0x60), g.max(0x60), b.max(0x60))
}

pub fn format_time(secs: u64) -> String {
    format_clock(secs)
}

/// Segoe Fluent Icons glyph for the transport button, matching reference playing state.
pub fn playing_glyph(playing: bool) -> &'static str {
    if playing { "\u{E769}" } else { "\u{E768}" } // Pause / Play
}

pub fn seek_ratio(position: u64, duration: u64) -> f32 {
    if duration == 0 {
        0.0
    } else {
        progress_ratio(position as f64, duration as f64)
    }
}

/// Shared thumb radius logic for the island timeline bar (DIP). Same 5.5 / 6.5 DIP blend
/// as the flyout slider so hover growth is consistent across surfaces.
pub fn island_slider_thumb_radius(hot_t: f32) -> f32 {
    let hot_t = if hot_t.is_finite() {
        hot_t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    5.5 + (6.5 - 5.5) * hot_t
}

/// Fractional timeline ratio for the island bar: `10.5 s / 40 s` must be `0.2625`, not a
/// whole-second `0.25`. Non-finite/empty timelines yield `None` (bar rendered static).
pub fn island_progress_ratio(position_secs: f64, duration_secs: f64) -> Option<f32> {
    if !position_secs.is_finite() || !duration_secs.is_finite() || duration_secs <= 0.0 {
        return None;
    }
    Some(progress_ratio(position_secs.max(0.0), duration_secs))
}

/// Ratio → thumb centre x (DIP, relative to the bar). The thumb travels `radius..width - radius`,
/// the exact inverse of [`island_slider_ratio_at`], so a click lands where the thumb is drawn.
pub fn island_slider_thumb_x(ratio: f32, width: f32, radius: f32) -> f32 {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    if width <= radius * 2.0 {
        return width * 0.5;
    }
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    radius + ratio * (width - radius * 2.0)
}

/// Pointer x (DIP, relative to the bar) → ratio using the thumb inset, matching the painter.
pub fn island_slider_ratio_at(x: f32, width: f32, radius: f32) -> f32 {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    if width <= radius * 2.0 || !x.is_finite() {
        return 0.0;
    }
    ((x - radius) / (width - radius * 2.0)).clamp(0.0, 1.0)
}

/// Applies a mouse-wheel remainder: `AudioWidget` uses 120 delta = 10%.
/// Returns `(new_pct, remainder)` so callers keep the fractional step across events.
pub fn volume_from_wheel(current_pct: u32, delta: i32, remainder: &mut i32) -> u32 {
    let total = *remainder + delta;
    let steps = total / 12; // 120 / 10% = 12 delta per percent
    *remainder = total % 12;
    (current_pct as i32 + steps).clamp(0, 100) as u32
}

/// Applies a mouse-wheel delta with a configurable percentage per 120-unit detent
/// (e.g. `pct_per_detent = 5` gives ±5% per standard wheel click with fractional carry).
pub fn volume_from_wheel_step(
    current_pct: u32,
    delta: i32,
    remainder: &mut i32,
    pct_per_detent: i32,
) -> u32 {
    let pct = pct_per_detent.clamp(1, 20);
    let total = *remainder + delta;
    let detents = total / 120;
    *remainder = total % 120;
    (current_pct as i32 + detents * pct).clamp(0, 100) as u32
}

// ---------------------------------------------------------------------------
// Per-app audio sessions.
// ---------------------------------------------------------------------------

/// Maps a `core_audio::AppAudioSession` into the widget-facing session using the
/// same stable id format as the mixer registry.
pub fn session_from_core(
    session: &opentaskbar_platform::core_audio::AppAudioSession,
) -> AudioAppSession {
    use opentaskbar_platform::core_audio::AppAudioSessionState;
    let volume = if session.volume.is_finite() {
        (session.volume.clamp(0.0, 1.0) * 100.0).round() as u32
    } else {
        0
    };
    let pid = session.process_id;
    let stem = executable_stem(&session.name);
    AudioAppSession {
        session_id: diagnostics::session_id(pid, stem),
        app_name: session.name.clone(),
        exe_path: None,
        volume,
        muted: session.muted || session.state == AppAudioSessionState::Unavailable,
        icon_glyph: 0xE7F5,
    }
}

/// Lists per-app audio sessions from the canonical WASAPI enumerator in `diagnostics`.
/// Volume is clamped through the same finite-value guard as the mixer registry.
pub fn list_app_sessions() -> Vec<AudioAppSession> {
    diagnostics::list_app_audio_sessions()
        .iter()
        .map(|s| AudioAppSession {
            session_id: s.id.clone(),
            app_name: s.label.clone(),
            exe_path: s.exe_path.clone(),
            volume: (s.volume.clamp(0.0, 1.0) * 100.0).round() as u32,
            muted: s.muted,
            icon_glyph: 0xE7F5,
        })
        .collect()
}

/// Writes one app's volume (0-100). Returns `false` for an unknown session or a failed write.
pub fn set_app_volume(session_id: &str, pct: u32) -> bool {
    diagnostics::set_app_volume(session_id, (pct.min(100) as f32) / 100.0)
}

/// Applies a slider ratio to one cached session row: writes the volume through
/// the row's stable session id and, on success, keeps the cached row in sync so
/// a spec rebuilt during a drag shows the value that was just set. `write` is
/// injected for tests; production passes [`set_app_volume`].
pub fn apply_app_volume(
    session: &mut AudioAppSession,
    ratio: f32,
    write: impl FnOnce(&str, u32) -> bool,
) -> bool {
    let pct = if ratio.is_finite() {
        (ratio.clamp(0.0, 1.0) * 100.0).round() as u32
    } else {
        0
    };
    let written = write(&session.session_id, pct);
    if written {
        session.volume = pct;
    }
    written
}

/// Mutes / unmutes one app session.
pub fn set_app_mute(session_id: &str, muted: bool) -> bool {
    diagnostics::set_app_mute(session_id, muted)
}

// ---------------------------------------------------------------------------
// N6: Lightweight 4-bar audio peak waveform & SMTC media session switcher.
// ---------------------------------------------------------------------------

static WAVEFORM_EPOCH: OnceLock<Instant> = OnceLock::new();
static SELECTED_SMTC_INDEX: AtomicUsize = AtomicUsize::new(0);
static SELECTED_SMTC_APP_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn selected_app_id_lock() -> &'static Mutex<Option<String>> {
    SELECTED_SMTC_APP_ID.get_or_init(|| Mutex::new(None))
}

/// Returns the SMTC `SourceAppUserModelId` last chosen by [`cycle_media_session`] or
/// [`select_media_source_id`], if any.
pub fn selected_media_source_id() -> Option<String> {
    selected_app_id_lock()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Explicitly selects an SMTC `SourceAppUserModelId` (or `None` to follow Windows' default).
pub fn select_media_source_id(source_id: Option<String>) {
    if let Ok(mut guard) = selected_app_id_lock().lock() {
        *guard = source_id.filter(|s| !s.trim().is_empty());
    }
}

/// Returns `true` when `source_app_id` belongs to a dedicated music/media player rather than
/// a general-purpose web browser (used as a tie-breaker in multi-session SMTC ranking).
pub(crate) fn is_dedicated_media_player(source_app_id: &str) -> bool {
    let lower = source_app_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let stem = normalized_source_stem(&lower);
    if matches!(
        stem,
        "mpv" | "vlc" | "cider" | "deezer" | "tidal" | "spotify"
    ) {
        return true;
    }
    [
        "spotify",
        "ytmdesktop",
        "youtubemusic",
        "youtube music",
        "youtube-music",
        "ytmusic",
        "peardesktop",
        "pear-desktop",
        "pear desktop",
        "cinhimbnkkaeohfgghhklpknlkffjgod",
        "deezer",
        "tidal",
        "applemusic",
        "apple.music",
        "apple music",
        "itunes",
        "cider",
        "soundcloud",
        "musicbee",
        "foobar",
        "vlc",
        "mpv.exe",
        "mpvnet",
        "mpv.net",
        "plexamp",
        "qobuz",
        "aimp",
        "winamp",
        "amazonmusic",
        "amazon music",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn normalized_source_stem(lower: &str) -> &str {
    let before_bang = lower.split('!').next().unwrap_or(lower);
    let before_pkg = before_bang.split('_').next().unwrap_or(before_bang);
    let stem = executable_stem(before_pkg);
    stem.rsplit('.').next().unwrap_or(stem).trim()
}

/// Turns a raw SMTC `SourceAppUserModelId` (e.g. `Spotify.exe`, `chrome.exe`,
/// `AppleInc.AppleMusicWin_...!...`, YouTube Music PWAs, Deezer, Cider, Zen, Arc) into a
/// concise, human-readable player name.
pub fn friendly_source_app_name(source_app_id: &str) -> String {
    let trimmed = source_app_id.trim();
    if trimmed.is_empty() {
        return loc::t(loc::Key::DynamicIslandShortMedia).to_owned();
    }
    let lower = trimmed.to_ascii_lowercase();
    // Dedicated players and PWAs must be matched before generic browsers so Chromium/Edge
    // PWA AUMIDs (e.g. `Chrome._crx_cinhimbnkkaeohfgghhklpknlkffjgod`) resolve to their app name.
    for (needle, label) in [
        ("cinhimbnkkaeohfgghhklpknlkffjgod", "YouTube Music"),
        ("ytmdesktop", "YouTube Music"),
        ("youtubemusic", "YouTube Music"),
        ("youtube music", "YouTube Music"),
        ("youtube-music", "YouTube Music"),
        ("ytmusic", "YouTube Music"),
        ("peardesktop", "YouTube Music"),
        ("pear-desktop", "YouTube Music"),
        ("pear desktop", "YouTube Music"),
        ("spotify", "Spotify"),
        ("deezer", "Deezer"),
        ("tidal", "TIDAL"),
        ("applemusic", "Apple Music"),
        ("apple.music", "Apple Music"),
        ("apple music", "Apple Music"),
        ("itunes", "iTunes"),
        ("cider", "Cider"),
        ("soundcloud", "SoundCloud"),
        ("musicbee", "MusicBee"),
        ("foobar", "foobar2000"),
        ("vlc", "VLC"),
        ("plexamp", "Plexamp"),
        ("qobuz", "Qobuz"),
        ("aimp", "AIMP"),
        ("winamp", "Winamp"),
        ("amazonmusic", "Amazon Music"),
        ("amazon music", "Amazon Music"),
        ("discord", "Discord"),
    ] {
        if lower.contains(needle) {
            return label.to_owned();
        }
    }

    let stem_lower = normalized_source_stem(&lower);
    if stem_lower == "mpv"
        || lower.contains("mpv.exe")
        || lower.contains("mpv.net")
        || lower.contains("mpvnet")
    {
        return "mpv".to_owned();
    }
    if stem_lower == "zen"
        || lower.contains("zen.exe")
        || lower.contains("zen_browser")
        || lower.contains("zen-browser")
        || lower.contains("zenbrowser")
    {
        return "Zen".to_owned();
    }
    if stem_lower == "arc" || lower.contains("arc.exe") || lower.contains("thebrowsercompany.arc") {
        return "Arc".to_owned();
    }

    for (needle, label) in [
        ("librewolf", "LibreWolf"),
        ("floorp", "Floorp"),
        ("firefox", "Firefox"),
        ("msedge", "Edge"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("chrome", "Chrome"),
    ] {
        if lower.contains(needle) {
            return label.to_owned();
        }
    }

    let before_bang = trimmed.split('!').next().unwrap_or(trimmed);
    let before_pkg = before_bang.split('_').next().unwrap_or(before_bang);
    let stem = executable_stem(before_pkg);
    let leaf = stem.rsplit('.').next().unwrap_or(stem).trim();
    if leaf.is_empty() {
        trimmed.to_owned()
    } else {
        super::prettify_app_stem(leaf)
    }
}

/// Pure envelope mapper turning a normalized `[0.0, 1.0]` peak level and elapsed phase seconds
/// into 4 balanced bar heights (`0..=100`).
pub(crate) fn waveform_bars_from_peak(peak: f32, phase_secs: f32) -> [u8; 4] {
    if !peak.is_finite() || peak <= 0.0 {
        return [0, 0, 0, 0];
    }
    const FREQS: [f32; 4] = [5.2, 6.7, 4.4, 7.3];
    const PHASES: [f32; 4] = [0.0, 1.1, 2.3, 3.5];
    const WEIGHTS: [f32; 4] = [0.78, 1.0, 0.88, 0.72];

    let level = peak.clamp(0.0, 1.0).powf(0.65);
    let mut bars = [0u8; 4];
    for i in 0..4 {
        let wave = 0.72 + 0.28 * (phase_secs * FREQS[i] + PHASES[i]).sin();
        let height = (level * 100.0 * WEIGHTS[i] * wave).round();
        bars[i] = height.clamp(0.0, 100.0) as u8;
    }
    bars
}

/// Samples the default render endpoint's master audio peak via `IAudioMeterInformation::GetPeakValue()`
/// and maps it into 4 balanced bar heights (`0..=100`).
///
/// Returns silence and releases the endpoint meter when playback stops.
pub fn sample_audio_waveform_bars(playing: bool) -> [u8; 4] {
    if !playing {
        // Idle: release the cached endpoint meter so a stopped player holds no COM objects.
        release_audio_meter_cache();
        return [0, 0, 0, 0];
    }
    let peak = read_master_output_peak().unwrap_or(0.0);
    let phase = WAVEFORM_EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_secs_f32();
    waveform_bars_from_peak(peak, phase)
}

/// How long a bound endpoint meter is trusted before the default device is re-resolved
/// (picks up default-endpoint switches that do not invalidate the old meter).
const METER_REBIND_INTERVAL: Duration = Duration::from_secs(10);
const METER_RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// Default-render-endpoint meter cached on the thread (COM apartment) that created it.
/// Field order matters: the interface is released before the apartment is uninitialized.
struct CachedMeter {
    meter: IAudioMeterInformation,
    bound_at: Instant,
    _com: ComInit,
}

#[derive(Default)]
struct OutputMeter {
    bound: Option<CachedMeter>,
    retry_at: Option<Instant>,
}

thread_local! {
    static OUTPUT_METER: std::cell::RefCell<OutputMeter> = const {
        std::cell::RefCell::new(OutputMeter { bound: None, retry_at: None })
    };
}

fn bind_output_meter() -> Option<CachedMeter> {
    let com = ComInit::new();
    // SAFETY: interfaces created here are owned by the returned value (or dropped before `com`).
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;
        let meter: IAudioMeterInformation = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(CachedMeter {
            meter,
            bound_at: Instant::now(),
            _com: com,
        })
    }
}

/// Reads the master peak from the cached endpoint meter. A failing `GetPeakValue`
/// (e.g. `AUDCLNT_E_DEVICE_INVALIDATED`) drops the cache and rebinds once; no active endpoint
/// yields `None` (callers fall back to silence).
fn read_master_output_peak() -> Option<f32> {
    OUTPUT_METER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let now = Instant::now();
        if slot.retry_at.is_some_and(|retry| now < retry) {
            return None;
        }
        if slot
            .bound
            .as_ref()
            .is_some_and(|c| c.bound_at.elapsed() >= METER_REBIND_INTERVAL)
        {
            slot.bound = None;
        }
        for _ in 0..2 {
            if slot.bound.is_none() {
                slot.bound = bind_output_meter();
            }
            let Some(cached) = &slot.bound else {
                break;
            };
            // SAFETY: the meter is owned by this apartment's thread-local cache.
            if let Ok(peak) = unsafe { cached.meter.GetPeakValue() } {
                slot.retry_at = None;
                return Some(peak);
            }
            slot.bound = None;
        }
        slot.retry_at = Some(Instant::now() + METER_RETRY_INTERVAL);
        None
    })
}

pub fn release_audio_meter_cache() {
    OUTPUT_METER.with(|slot| *slot.borrow_mut() = OutputMeter::default());
}

/// Cycles to the next active/paused Windows SMTC media session (e.g. Spotify, Chrome/YouTube,
/// Apple Music) so clicking album art switches the active media source cleanly.
pub fn cycle_media_session() -> bool {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };

    let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return false;
    };
    let Ok(manager) = op.join() else {
        return false;
    };
    let Ok(sessions) = manager.GetSessions() else {
        return false;
    };
    let Ok(count) = sessions.Size() else {
        return false;
    };

    let mut candidates = Vec::new();
    for i in 0..count {
        let Ok(session) = sessions.GetAt(i) else {
            continue;
        };
        let is_active_or_paused = session
            .GetPlaybackInfo()
            .ok()
            .and_then(|info| info.PlaybackStatus().ok())
            .is_some_and(|st| {
                st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                    || st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
                    || st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Changing
            });
        if !is_active_or_paused {
            continue;
        }
        let source_id = session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if !source_id.is_empty()
            && !candidates
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&source_id))
        {
            candidates.push(source_id);
        }
    }

    if candidates.is_empty() {
        if let Ok(mut guard) = selected_app_id_lock().lock() {
            *guard = None;
        }
        SELECTED_SMTC_INDEX.store(0, Ordering::Relaxed);
        return false;
    }

    let current_id = selected_media_source_id();
    let next_idx = if let Some(cur) = current_id
        && let Some(pos) = candidates
            .iter()
            .position(|id| id.eq_ignore_ascii_case(&cur))
    {
        (pos + 1) % candidates.len()
    } else {
        (SELECTED_SMTC_INDEX.load(Ordering::Relaxed) + 1) % candidates.len()
    };

    SELECTED_SMTC_INDEX.store(next_idx, Ordering::Relaxed);
    if let Ok(mut guard) = selected_app_id_lock().lock() {
        *guard = Some(candidates[next_idx].clone());
    }
    candidates.len() > 1
}

#[cfg(test)]
#[path = "../tests/unit/media_ext_tests.rs"]
mod tests;
