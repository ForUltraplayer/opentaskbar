//! Bounded, allowlisted collection of local diagnostic data.
//!
//! Every input is an explicitly named file below the OpenTaskbar data
//! directory or a read-only system API. Nothing is discovered by walking a
//! directory, and no file is read through a reparse point. Free-form text is
//! passed through [`RedactionTerms`] before it reaches a package.

use std::collections::VecDeque;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::archive::ensure_no_reparse_point;
use super::redact::RedactionTerms;
use super::{DiagnosticError, MAX_FILE_BYTES};

/// Journal file names shared with the recovery writers.
pub const TASKBAR_STATE_JOURNAL: &str = "taskbar-state.txt";
pub const TASKBAR_CONTENT_JOURNAL: &str = "taskbar-content.txt";
pub const FLYOUT_POSITIONS_JOURNAL: &str = "flyout-positions.txt";
pub const SHUTDOWN_MARKER: &str = "shutdown-in-progress.txt";

/// Byte cap for one journal file; the real files are a few dozen bytes.
const MAX_JOURNAL_BYTES: u64 = 64 * 1024;
/// Byte cap for the shutdown marker before redaction.
const MAX_MARKER_BYTES: u64 = 2 * 1024;
/// Maximum retained crash/error lines in the summary.
const MAX_CRASH_ENTRIES: usize = 30;
/// Maximum characters retained per crash entry.
const MAX_CRASH_ENTRY_CHARS: usize = 400;

/// Paths and redaction terms one collection run uses. Explicit so tests can
/// point the engine at a temporary directory without mutating the process
/// environment.
#[derive(Clone, Debug)]
pub struct DiagnosticSources {
    pub app_data_dir: PathBuf,
    pub settings_path: PathBuf,
    pub log_path: PathBuf,
    pub rotated_log_path: PathBuf,
    pub redaction: RedactionTerms,
}

impl DiagnosticSources {
    #[must_use]
    pub fn from_environment() -> Self {
        let app_data_dir = opentaskbar_core::paths::shared_app_data_dir();
        let log_path = opentaskbar_core::paths::rust_log_path();
        let rotated_log_path =
            log_path.with_file_name(opentaskbar_core::log::RUST_LOG_BACKUP_FILE_NAME);
        Self {
            settings_path: opentaskbar_core::paths::settings_path(),
            app_data_dir,
            log_path,
            rotated_log_path,
            redaction: RedactionTerms::from_environment(),
        }
    }
}

// ---------------------------------------------------------------------------
// System information
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub windows: WindowsInfo,
    pub architecture: ArchitectureInfo,
    pub gpu: Vec<GpuInfo>,
    pub monitors: Vec<MonitorSummary>,
    pub dpi: DpiInfo,
    pub opentaskbar: OpenTaskbarInfo,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsInfo {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub is_windows_11: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchitectureInfo {
    pub process: &'static str,
    pub os: String,
    pub pointer_width: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub name: String,
    pub vendor_id: String,
    pub device_id: String,
    pub dedicated_video_memory_mb: u64,
    pub software: bool,
    pub driver_version: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorSummary {
    pub width: i32,
    pub height: i32,
    pub dpi_scale_percent: u32,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DpiInfo {
    pub system_dpi: u32,
    pub system_scale_percent: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTaskbarInfo {
    pub version: String,
    pub install_channel: crate::app_identity::InstallChannel,
}

/// Case-insensitive Windows path prefix test without allocating per component.
/// Installation channel of the running process.
pub(super) fn current_install_channel() -> crate::app_identity::InstallChannel {
    crate::app_identity::install_channel()
}

/// Reads and projects the user's settings file.
///
/// A missing or rejected file becomes a small availability object; the raw
/// file is never copied into a package, so malformed content (which may hold
/// secrets or personal paths) cannot leak through an error path.
pub fn settings_snapshot(sources: &DiagnosticSources) -> Result<Vec<u8>, DiagnosticError> {
    ensure_no_reparse_point(&sources.settings_path)?;
    let value = match opentaskbar_core::settings::try_load_from(&sources.settings_path) {
        Ok(settings) => serde_json::to_value(super::allowlist::project(&settings))
            .map_err(|error| DiagnosticError::Serialize(error.to_string()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            serde_json::json!({"available": false, "reason": "not-found"})
        }
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            serde_json::json!({"available": false, "reason": "invalid"})
        }
        Err(_) => serde_json::json!({"available": false, "reason": "unreadable"}),
    };
    serde_json::to_vec_pretty(&value).map_err(|error| DiagnosticError::Serialize(error.to_string()))
}

fn architecture_info() -> ArchitectureInfo {
    let process = std::env::consts::ARCH;
    // On WOW64, PROCESSOR_ARCHITEW6432 is the native OS architecture; the
    // plain PROCESSOR_ARCHITECTURE is the process architecture. Reporting
    // both makes an x86-on-x64 build distinguishable without guessing.
    let os = std::env::var("PROCESSOR_ARCHITEW6432")
        .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
        .unwrap_or_else(|_| process.to_owned());
    ArchitectureInfo {
        process,
        os,
        pointer_width: usize::BITS,
    }
}

#[repr(C)]
struct RtlOsVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(info: *mut RtlOsVersionInfo) -> i32;
}

fn windows_info() -> WindowsInfo {
    // SAFETY: `RtlOsVersionInfo` is the documented `RTL_OSVERSIONINFOW`
    // layout, fully initialised with its own size before the call.
    let mut info = RtlOsVersionInfo {
        size: size_of::<RtlOsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        csd: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&raw mut info) };
    if status < 0 {
        return WindowsInfo {
            major: 0,
            minor: 0,
            build: 0,
            is_windows_11: crate::win32_helpers::is_windows_11(),
        };
    }
    WindowsInfo {
        major: info.major,
        minor: info.minor,
        build: info.build,
        is_windows_11: crate::win32_helpers::is_windows_11(),
    }
}

/// `ID3D11Device` GUID, the interface DXGI reports the user-mode driver
/// version for. Defined locally so diagnostics do not link a D3D device.
const D3D11_DEVICE_GUID: u128 = 0xdb6f6ddb_ac77_4e88_8253_819df9bbf140;

fn format_umd_version(packed: i64) -> String {
    let value = packed as u64;
    format!(
        "{}.{}.{}.{}",
        (value >> 48) & 0xFFFF,
        (value >> 32) & 0xFFFF,
        (value >> 16) & 0xFFFF,
        value & 0xFFFF
    )
}

fn gpu_info() -> (Vec<GpuInfo>, Option<String>) {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };

    // SAFETY: DXGI writes one factory interface into the returned COM object;
    // every adapter is released by its Rust wrapper at the end of the loop.
    let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
        Ok(factory) => factory,
        Err(error) => {
            return (
                Vec::new(),
                Some(format!("DXGI factory unavailable: {error}")),
            );
        }
    };
    let mut adapters = Vec::new();
    for index in 0..16u32 {
        // SAFETY: `index` is a plain adapter ordinal; the interface is owned.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: the adapter described its own static info; no borrowed memory.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let name = String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .trim()
            .to_owned();
        let guid = windows::core::GUID::from_u128(D3D11_DEVICE_GUID);
        // SAFETY: `guid` is a valid GUID for the duration of the call.
        let driver_version = unsafe { adapter.CheckInterfaceSupport(&raw const guid) }
            .ok()
            .map(format_umd_version);
        adapters.push(GpuInfo {
            name: if name.is_empty() {
                "Unknown adapter".to_owned()
            } else {
                name
            },
            vendor_id: format!("0x{:04X}", desc.VendorId),
            device_id: format!("0x{:04X}", desc.DeviceId),
            dedicated_video_memory_mb: desc.DedicatedVideoMemory as u64 / (1024 * 1024),
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            driver_version,
        });
    }
    (adapters, None)
}

fn monitor_summaries() -> (Vec<MonitorSummary>, DpiInfo) {
    let monitors = crate::monitors::enumerate_monitors();
    let summaries = monitors
        .iter()
        .map(|monitor| MonitorSummary {
            width: monitor.width(),
            height: monitor.height(),
            dpi_scale_percent: (monitor.dpi_scale * 100.0).round() as u32,
            primary: monitor.is_primary,
        })
        .collect();
    // SAFETY: reads the process-wide DPI established at startup; no pointers.
    let system_dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() };
    let dpi = DpiInfo {
        system_dpi,
        system_scale_percent: (system_dpi as f32 / 96.0 * 100.0).round() as u32,
    };
    (summaries, dpi)
}

/// Collects system information. Failures are reported as notes instead of
/// aborting the whole package; each subsystem is optional.
#[must_use]
pub fn system_info() -> SystemInfo {
    let mut notes = Vec::new();
    let (gpu, gpu_error) = gpu_info();
    if let Some(error) = gpu_error {
        notes.push(error);
    }
    let (monitors, dpi) = monitor_summaries();
    if monitors.is_empty() {
        notes.push("No display monitors were enumerated.".to_owned());
    }
    SystemInfo {
        windows: windows_info(),
        architecture: architecture_info(),
        gpu,
        monitors,
        dpi,
        opentaskbar: OpenTaskbarInfo {
            version: crate::update::DISPLAY_VERSION.to_owned(),
            install_channel: current_install_channel(),
        },
        notes,
    }
}

// ---------------------------------------------------------------------------
// Bounded text reads
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct BoundedText {
    text: String,
    truncated: bool,
    original_len: u64,
}

/// Reads at most `limit` bytes from `path`, lossily decoding UTF-8 and then
/// redacting. Missing files are `Ok(None)`; unsafe paths and I/O errors abort.
fn read_bounded_text(
    path: &Path,
    limit: u64,
    redaction: &RedactionTerms,
) -> Result<Option<BoundedText>, DiagnosticError> {
    ensure_no_reparse_point(path)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(DiagnosticError::Io(error)),
    };
    let original_len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(DiagnosticError::Io)?;
    let mut truncated = bytes.len() as u64 > limit;
    if truncated {
        bytes.truncate(limit as usize);
        // Prefer a line boundary so the truncation marker starts on its own line.
        if let Some(position) = bytes.iter().rposition(|byte| *byte == b'\n') {
            bytes.truncate(position + 1);
        }
    }
    let mut text = redaction.redact(&String::from_utf8_lossy(&bytes));
    if text.len() as u64 > limit {
        truncated = true;
    }
    if truncated {
        // The marker is part of the file budget: reserve its length first so
        // the bounded file never exceeds `limit` after the marker is appended.
        let marker = format!(
            "\n[diagnostics: content truncated after {limit} bytes of a {original_len}-byte file]\n"
        );
        let budget = (limit as usize).saturating_sub(marker.len());
        let mut cut = budget.min(text.len());
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str(&marker);
    }
    Ok(Some(BoundedText {
        text,
        truncated,
        original_len,
    }))
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "log.txt".to_owned()
    } else {
        cleaned
    }
}

/// One redacted log file ready to be written into a package.
#[derive(Clone, Debug)]
pub struct LogFile {
    pub name: String,
    pub text: String,
    pub truncated: bool,
    pub original_len: u64,
}

/// Reads `log.txt` and its rotated sibling. Rotation can rename or replace
/// either file between the two opens; each handle then keeps reading the file
/// it opened, and a missing file is simply omitted.
pub fn log_files(sources: &DiagnosticSources) -> Result<Vec<LogFile>, DiagnosticError> {
    let mut files = Vec::new();
    for path in [&sources.log_path, &sources.rotated_log_path] {
        if let Some(bounded) = read_bounded_text(path, MAX_FILE_BYTES, &sources.redaction)? {
            let name = safe_file_name(&path.file_name().unwrap_or_default().to_string_lossy());
            files.push(LogFile {
                name: format!("logs/{name}"),
                text: bounded.text,
                truncated: bounded.truncated,
                original_len: bounded.original_len,
            });
        }
    }
    Ok(files)
}

// ---------------------------------------------------------------------------
// Crash summary
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashSummary {
    pub error_lines: usize,
    pub panic_lines: usize,
    pub watchdog_lines: usize,
    pub entries_truncated: bool,
    pub entries: Vec<String>,
}

impl CrashSummary {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Summarizes recent error/panic/watchdog lines from already-redacted logs.
#[must_use]
pub fn crash_summary(logs: &[LogFile]) -> CrashSummary {
    let mut summary = CrashSummary {
        error_lines: 0,
        panic_lines: 0,
        watchdog_lines: 0,
        entries_truncated: false,
        entries: Vec::new(),
    };
    let mut entries: VecDeque<String> = VecDeque::new();
    for log in logs {
        for line in log.text.lines() {
            let lower = line.to_ascii_lowercase();
            let is_error = lower.contains("[error]");
            let is_panic = lower.contains("panic");
            let is_watchdog = lower.contains("watchdog");
            if !(is_error || is_panic || is_watchdog) {
                continue;
            }
            summary.error_lines += usize::from(is_error);
            summary.panic_lines += usize::from(is_panic);
            summary.watchdog_lines += usize::from(is_watchdog);
            let mut entry: String = line.chars().take(MAX_CRASH_ENTRY_CHARS).collect();
            if line.chars().count() > MAX_CRASH_ENTRY_CHARS {
                entry.push('…');
            }
            if entries.len() == MAX_CRASH_ENTRIES {
                entries.pop_front();
                summary.entries_truncated = true;
            }
            entries.push_back(entry);
        }
    }
    summary.entries = entries.into();
    summary
}

// ---------------------------------------------------------------------------
// Recovery journal
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryJournal {
    pub pending_taskbar_replacement: bool,
    pub files: Vec<JournalEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub name: &'static str,
    pub present: bool,
    pub size_bytes: u64,
    /// Allowlisted summary built only from parsed numbers, line counts or a
    /// redacted marker. Raw journal text is never included.
    pub summary: serde_json::Value,
}

fn read_small(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, DiagnosticError> {
    ensure_no_reparse_point(path)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(DiagnosticError::Io(error)),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(DiagnosticError::Io)?;
    bytes.truncate(limit as usize);
    Ok(Some(bytes))
}

fn parse_state_journal(bytes: &[u8], mask: u32) -> Option<u32> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|state| state & !mask == 0)
}

fn taskbar_state_summary(bytes: &[u8]) -> serde_json::Value {
    let state = parse_state_journal(bytes, 0x03);
    serde_json::json!({
        "valid": state.is_some(),
        "state": state,
        "autoHide": state.is_some_and(|state| state & 0x01 != 0),
        "alwaysOnTop": state.is_some_and(|state| state & 0x02 != 0),
    })
}

fn taskbar_content_summary(bytes: &[u8]) -> serde_json::Value {
    let mask = parse_state_journal(bytes, 0x0F);
    serde_json::json!({
        "valid": mask.is_some(),
        "visibleChildrenMask": mask,
    })
}

/// Reads the fixed recovery-journal allowlist. Never walks the directory.
pub fn recovery_journal(sources: &DiagnosticSources) -> Result<RecoveryJournal, DiagnosticError> {
    let state_path = sources.app_data_dir.join(TASKBAR_STATE_JOURNAL);
    let content_path = sources.app_data_dir.join(TASKBAR_CONTENT_JOURNAL);
    let flyout_path = sources.app_data_dir.join(FLYOUT_POSITIONS_JOURNAL);
    let marker_path = sources.app_data_dir.join(SHUTDOWN_MARKER);

    let state = read_small(&state_path, MAX_JOURNAL_BYTES)?;
    let content = read_small(&content_path, MAX_JOURNAL_BYTES)?;
    let flyout = read_small(&flyout_path, MAX_JOURNAL_BYTES)?;
    let marker = read_small(&marker_path, MAX_MARKER_BYTES)?;

    let mut files = Vec::new();
    files.push(JournalEntry {
        name: TASKBAR_STATE_JOURNAL,
        present: state.is_some(),
        size_bytes: state.as_ref().map_or(0, |bytes| bytes.len() as u64),
        summary: state
            .as_deref()
            .map_or(serde_json::json!({"valid": false}), taskbar_state_summary),
    });
    files.push(JournalEntry {
        name: TASKBAR_CONTENT_JOURNAL,
        present: content.is_some(),
        size_bytes: content.as_ref().map_or(0, |bytes| bytes.len() as u64),
        summary: content
            .as_deref()
            .map_or(serde_json::json!({"valid": false}), taskbar_content_summary),
    });
    files.push(JournalEntry {
        name: FLYOUT_POSITIONS_JOURNAL,
        present: flyout.is_some(),
        size_bytes: flyout.as_ref().map_or(0, |bytes| bytes.len() as u64),
        // Positions and tags can name windows or displays; only structure.
        summary: serde_json::json!({
            "lineCount": flyout.as_deref().map_or(0, |bytes| String::from_utf8_lossy(bytes).lines().count()),
        }),
    });
    files.push(JournalEntry {
        name: SHUTDOWN_MARKER,
        present: marker.is_some(),
        size_bytes: marker.as_ref().map_or(0, |bytes| bytes.len() as u64),
        summary: serde_json::json!({
            "reason": marker.as_deref().map(|bytes| {
                let text = sources.redaction.redact(&String::from_utf8_lossy(bytes));
                text.chars().take(200).collect::<String>()
            }),
        }),
    });
    Ok(RecoveryJournal {
        pending_taskbar_replacement: state.is_some(),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn umd_version_unpacks_four_16_bit_fields() {
        let packed = (31u64 << 48) | (1u64 << 16) | 0x0387;
        assert_eq!(format_umd_version(packed as i64), "31.0.1.903");
    }

    #[test]
    fn journal_parser_rejects_out_of_range_bits_and_garbage() {
        assert_eq!(parse_state_journal(b"0", 0x03), Some(0));
        assert_eq!(taskbar_state_summary(b"3")["alwaysOnTop"], true);
        assert_eq!(parse_state_journal(b"4", 0x03), None);
        assert_eq!(parse_state_journal(b"1x", 0x03), None);
        assert_eq!(parse_state_journal(b"", 0x03), None);
        assert_eq!(taskbar_content_summary(b"15")["visibleChildrenMask"], 15);
        assert_eq!(taskbar_content_summary(b"16")["valid"], false);
    }
}
