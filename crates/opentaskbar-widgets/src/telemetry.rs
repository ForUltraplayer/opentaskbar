//! Native Win32 telemetry providers for all 23 dock widgets.
//!
//! Includes CPU/RAM + 60-sample sparkline history + top processes by memory, Core Audio output &
//! input (microphone) volume/mute/device names, media transport keys, network throughput + session
//! totals (`GetIfTable2`), system battery, Bluetooth PnP device battery, fixed storage drives,
//! keyboard layout switcher with localized display names, day progress, cached weather (Open-Meteo),
//! Recycle Bin status, AI CLI credential presence, and optional GPU usage/temperature sampling.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{ClockDateFormat, ClockDateStyle, DockSettings};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eMultimedia, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    STGM_READ,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, FARPROC, FILETIME, FreeLibrary, HMODULE, LocalFree, SYSTEMTIME, WAIT_OBJECT_0,
};
use windows_sys::Win32::Globalization::{
    GetLocaleInfoW, LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW, LoadLibraryW,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::{
    EnumProcesses, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, RegCloseKey, RegNotifyChangeKeyValue,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetProcessTimes, GetSystemTimes, INFINITE, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardLayoutList, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
    VK_MEDIA_PREV_TRACK,
};
use windows_sys::Win32::UI::Shell::{
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO,
    SHQueryRecycleBinW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_INPUTLANGCHANGEREQUEST,
};

#[cfg(test)]
use opentaskbar_platform::http::parse_retry_after as parse_retry_after_header;

mod ai;
mod ai_key_format;
mod analytics;
mod app_traffic;
mod audio;
mod audio_cache;
mod bluetooth;
/// Shared lifecycle status for live-fetched widget symbol catalogs (zero hardcoded fallbacks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SymbolCatalogStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed,
}

mod crypto;
mod currency;
mod detail;
mod developer;
mod email;
mod git_status;
mod github_activity;
mod gpu;
pub mod holidays;
mod http;
mod kick;
mod markets;
mod model;
mod network;
mod night_light;
mod prayer;
mod sample_cache;
mod seek;
mod smtc;
mod social;
mod stock_market;
mod storage_cleanup;
mod twitch;
mod weather;
pub mod worker_pool;
mod worldclock;

pub use self::ai::*;
pub use self::ai_key_format::*;
pub use self::analytics::*;
pub use self::app_traffic::*;
pub use self::audio::*;
pub use self::audio_cache::*;
pub use self::bluetooth::*;
pub use self::crypto::*;
pub use self::currency::*;
pub use self::detail::*;
pub use self::developer::*;
pub use self::email::*;
pub use self::git_status::*;
pub use self::github_activity::*;
pub use self::gpu::*;
pub use self::http::*;
pub use self::kick::*;
pub use self::markets::*;
pub use self::model::*;
pub use self::network::*;
pub use self::night_light::*;
pub use self::prayer::*;
pub use self::sample_cache::*;
pub use self::seek::*;
pub use self::smtc::*;
pub use self::social::*;
pub use self::stock_market::*;
pub use self::storage_cleanup::*;
pub use self::twitch::*;
pub use self::weather::*;
pub use self::worker_pool::shutdown as shutdown_worker_pool;
pub use self::worldclock::*;

#[cfg(test)]
#[path = "../tests/unit/telemetry_night_light_tests.rs"]
mod night_light_tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_full_detail_tests.rs"]
mod full_detail_tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_currency_tests.rs"]
mod currency_tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_crypto_tests.rs"]
mod crypto_tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_sweep_parity_tests.rs"]
mod sweep_parity_tests;

#[cfg(test)]
#[path = "../tests/unit/telemetry_media_snapshot_tests.rs"]
mod media_snapshot_tests;

#[cfg(test)]
#[path = "../tests/unit/analytics_tests.rs"]
mod analytics_tests;
#[cfg(test)]
#[path = "../tests/unit/telemetry_app_traffic_tests.rs"]
mod app_traffic_tests;
#[cfg(test)]
#[path = "../tests/unit/worldclock_notes_tests.rs"]
mod worldclock_notes_tests;
