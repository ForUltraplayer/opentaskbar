//! Live power mode overlay and power plan discovery, switching, and OS notifications.
//!
//! Uses `powrprof.dll` APIs for per-source power mode overlays (separate battery and
//! plugged-in preferences) and power plan enumeration/activation, paired with
//! `RegisterPowerSettingNotification` and effective power mode callbacks so the widget
//! stays completely event-driven with zero polling.

use std::ffi::c_void;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_CALL_NOT_IMPLEMENTED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA,
    ERROR_NO_MORE_ITEMS, ERROR_NOT_SUPPORTED, ERROR_PROC_NOT_FOUND, ERROR_SUCCESS, HANDLE, HWND,
    LocalFree,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Power::{
    ACCESS_SCHEME, EFFECTIVE_POWER_MODE, EFFECTIVE_POWER_MODE_CALLBACK, EFFECTIVE_POWER_MODE_V1,
    EFFECTIVE_POWER_MODE_V2, GetSystemPowerStatus, HPOWERNOTIFY, POWERBROADCAST_SETTING,
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
    RegisterPowerSettingNotification, SYSTEM_POWER_STATUS, UnregisterPowerSettingNotification,
};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, PBT_APMPOWERSTATUSCHANGE, PBT_POWERSETTINGCHANGE, PostMessageW,
};
use windows_sys::core::GUID;

use crate::win32_helpers::wide;

/// 128-bit GUID value independent of raw FFI struct layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Guid128 {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid128 {
    /// Constructs a GUID from its canonical parts.
    #[must_use]
    pub const fn from_parts(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }

    /// Returns `true` when all 128 bits are zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.data1 == 0
            && self.data2 == 0
            && self.data3 == 0
            && matches!(self.data4, [0, 0, 0, 0, 0, 0, 0, 0])
    }

    /// Converts into the raw system `GUID`.
    #[must_use]
    pub const fn to_sys_guid(self) -> GUID {
        GUID {
            data1: self.data1,
            data2: self.data2,
            data3: self.data3,
            data4: self.data4,
        }
    }

    /// Converts from a raw system `GUID`.
    #[must_use]
    pub const fn from_sys_guid(guid: GUID) -> Self {
        Self {
            data1: guid.data1,
            data2: guid.data2,
            data3: guid.data3,
            data4: guid.data4,
        }
    }

    /// Parses a hyphenated GUID with optional surrounding braces (`{...}`).
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        let trimmed = raw
            .trim()
            .trim_start_matches('{')
            .trim_end_matches('}')
            .trim();
        if !trimmed.is_ascii() {
            return None;
        }
        let mut parts = trimmed.split('-');
        let p1 = parts.next()?;
        let p2 = parts.next()?;
        let p3 = parts.next()?;
        let p4 = parts.next()?;
        let p5 = parts.next()?;
        if parts.next().is_some()
            || p1.len() != 8
            || p2.len() != 4
            || p3.len() != 4
            || p4.len() != 4
            || p5.len() != 12
        {
            return None;
        }
        let data1 = u32::from_str_radix(p1, 16).ok()?;
        let data2 = u16::from_str_radix(p2, 16).ok()?;
        let data3 = u16::from_str_radix(p3, 16).ok()?;
        let mut data4 = [0u8; 8];
        data4[0] = u8::from_str_radix(&p4[0..2], 16).ok()?;
        data4[1] = u8::from_str_radix(&p4[2..4], 16).ok()?;
        for (i, slot) in data4[2..].iter_mut().enumerate() {
            let offset = i * 2;
            *slot = u8::from_str_radix(&p5[offset..offset + 2], 16).ok()?;
        }
        Some(Self {
            data1,
            data2,
            data3,
            data4,
        })
    }
}

impl fmt::Display for Guid128 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1,
            self.data2,
            self.data3,
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7],
        )
    }
}

// --- Power mode overlay GUIDs ---

/// Best power efficiency overlay (`961cc777-2547-4f9d-8174-7d86181b8a7a`).
pub const GUID_POWER_MODE_BEST_EFFICIENCY: Guid128 = Guid128::from_parts(
    0x961c_c777,
    0x2547,
    0x4f9d,
    [0x81, 0x74, 0x7d, 0x86, 0x18, 0x1b, 0x8a, 0x7a],
);

/// Balanced / default overlay (`00000000-0000-0000-0000-000000000000`).
pub const GUID_POWER_MODE_BALANCED: Guid128 =
    Guid128::from_parts(0, 0, 0, [0, 0, 0, 0, 0, 0, 0, 0]);

/// Legacy high-performance overlay (`3af9b8d9-7c97-431d-ad78-34a8bfea439f`).
pub const GUID_POWER_MODE_LEGACY_PERFORMANCE: Guid128 = Guid128::from_parts(
    0x3af9_b8d9,
    0x7c97,
    0x431d,
    [0xad, 0x78, 0x34, 0xa8, 0xbf, 0xea, 0x43, 0x9f],
);

/// Best performance overlay (`ded574b5-45a0-4f42-8737-46345c09c238`).
pub const GUID_POWER_MODE_BEST_PERFORMANCE: Guid128 = Guid128::from_parts(
    0xded5_74b5,
    0x45a0,
    0x4f42,
    [0x87, 0x37, 0x46, 0x34, 0x5c, 0x09, 0xc2, 0x38],
);

// --- Standard power plan GUIDs (used only for deterministic ordering) ---

pub const GUID_PLAN_POWER_SAVER: Guid128 = Guid128::from_parts(
    0xa184_1308,
    0x3541,
    0x4fab,
    [0xbc, 0x81, 0xf7, 0x15, 0x56, 0xf2, 0x0b, 0x4a],
);

pub const GUID_PLAN_BALANCED: Guid128 = Guid128::from_parts(
    0x381b_4222,
    0xf694,
    0x41f0,
    [0x96, 0x85, 0xff, 0x5b, 0xb2, 0x60, 0xdf, 0x2e],
);

pub const GUID_PLAN_HIGH_PERFORMANCE: Guid128 = Guid128::from_parts(
    0x8c5e_7fda,
    0xe8bf,
    0x4a96,
    [0x9a, 0x85, 0xa6, 0xe2, 0x3a, 0x8c, 0x63, 0x5c],
);

pub const GUID_PLAN_ULTIMATE_PERFORMANCE: Guid128 = Guid128::from_parts(
    0xe9a4_2b02,
    0xd5df,
    0x448d,
    [0xaa, 0x00, 0x03, 0xf1, 0x47, 0x49, 0xeb, 0x61],
);

// --- Power setting notification GUIDs ---

const GUID_ACTIVE_POWERSCHEME: Guid128 = Guid128::from_parts(
    0x31f9_f286,
    0x5084,
    0x42fe,
    [0xb7, 0x20, 0x2b, 0x02, 0x64, 0x99, 0x37, 0x63],
);

const GUID_POWERSCHEME_PERSONALITY: Guid128 = Guid128::from_parts(
    0x245d_8541,
    0x3943,
    0x4422,
    [0xb0, 0x25, 0x13, 0xa7, 0x84, 0xf6, 0x79, 0xb7],
);

const GUID_ACDC_POWER_SOURCE: Guid128 = Guid128::from_parts(
    0x5d3e_9a59,
    0xe9d5,
    0x4b00,
    [0xa6, 0xbd, 0xff, 0x34, 0xff, 0x51, 0x65, 0x48],
);

const GUID_POWER_SAVING_STATUS: Guid128 = Guid128::from_parts(
    0xe009_58c0,
    0xc213,
    0x4ace,
    [0xac, 0x77, 0xfe, 0xcc, 0xed, 0x2e, 0xee, 0xa5],
);

const GUID_ENERGY_SAVER_STATUS: Guid128 = Guid128::from_parts(
    0x550e_8400,
    0xe29b,
    0x41d4,
    [0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00],
);

const WATCHED_SETTING_GUIDS: [Guid128; 5] = [
    GUID_ACTIVE_POWERSCHEME,
    GUID_POWERSCHEME_PERSONALITY,
    GUID_ACDC_POWER_SOURCE,
    GUID_POWER_SAVING_STATUS,
    GUID_ENERGY_SAVER_STATUS,
];

/// Power mode overlay setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PowerMode {
    BestEfficiency,
    #[default]
    Balanced,
    BestPerformance,
}

impl PowerMode {
    /// Canonical UI display order.
    pub const ALL: [Self; 3] = [Self::BestEfficiency, Self::Balanced, Self::BestPerformance];

    /// Maps an overlay GUID to a [`PowerMode`]. Unknown or zero GUIDs map to [`Self::Balanced`].
    #[must_use]
    pub const fn from_overlay_guid(guid: Guid128) -> Self {
        if guid.data1 == GUID_POWER_MODE_BEST_EFFICIENCY.data1
            && guid.data2 == GUID_POWER_MODE_BEST_EFFICIENCY.data2
            && guid.data3 == GUID_POWER_MODE_BEST_EFFICIENCY.data3
            && eq_bytes8(guid.data4, GUID_POWER_MODE_BEST_EFFICIENCY.data4)
        {
            Self::BestEfficiency
        } else if (guid.data1 == GUID_POWER_MODE_BEST_PERFORMANCE.data1
            && guid.data2 == GUID_POWER_MODE_BEST_PERFORMANCE.data2
            && guid.data3 == GUID_POWER_MODE_BEST_PERFORMANCE.data3
            && eq_bytes8(guid.data4, GUID_POWER_MODE_BEST_PERFORMANCE.data4))
            || (guid.data1 == GUID_POWER_MODE_LEGACY_PERFORMANCE.data1
                && guid.data2 == GUID_POWER_MODE_LEGACY_PERFORMANCE.data2
                && guid.data3 == GUID_POWER_MODE_LEGACY_PERFORMANCE.data3
                && eq_bytes8(guid.data4, GUID_POWER_MODE_LEGACY_PERFORMANCE.data4))
        {
            Self::BestPerformance
        } else {
            Self::Balanced
        }
    }

    /// Returns the overlay GUID for this mode.
    #[must_use]
    pub const fn to_overlay_guid(self) -> Guid128 {
        match self {
            Self::BestEfficiency => GUID_POWER_MODE_BEST_EFFICIENCY,
            Self::Balanced => GUID_POWER_MODE_BALANCED,
            Self::BestPerformance => GUID_POWER_MODE_BEST_PERFORMANCE,
        }
    }

    /// Maps an `EFFECTIVE_POWER_MODE` enum value to a [`PowerMode`].
    #[must_use]
    pub const fn from_effective_mode(raw: i32) -> Self {
        match raw {
            0 | 1 => Self::BestEfficiency,
            3..=6 => Self::BestPerformance,
            _ => Self::Balanced,
        }
    }

    /// Normalized gauge position in `[0.0, 1.0]`.
    #[must_use]
    pub const fn gauge_ratio(self) -> f32 {
        match self {
            Self::BestEfficiency => 0.14,
            Self::Balanced => 0.50,
            Self::BestPerformance => 0.88,
        }
    }
}

#[must_use]
const fn eq_bytes8(a: [u8; 8], b: [u8; 8]) -> bool {
    a[0] == b[0]
        && a[1] == b[1]
        && a[2] == b[2]
        && a[3] == b[3]
        && a[4] == b[4]
        && a[5] == b[5]
        && a[6] == b[6]
        && a[7] == b[7]
}

/// Active power supply state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PowerSource {
    OnBattery,
    #[default]
    PluggedIn,
}

/// A single enumerated system power plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerPlan {
    pub id: Guid128,
    pub name: String,
    pub is_active: bool,
}

/// Errors returned when changing a power mode or plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerModeError {
    /// The host OS or hardware does not expose this power API.
    Unavailable,
    /// Changing the setting was blocked by policy or permissions.
    AccessDenied,
    /// An unexpected OS error code was returned.
    Failed(u32),
}

impl fmt::Display for PowerModeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => write!(f, "power setting API unavailable"),
            Self::AccessDenied => write!(f, "access denied changing power setting"),
            Self::Failed(code) => write!(f, "power setting call failed (error {code})"),
        }
    }
}

impl std::error::Error for PowerModeError {}

/// Immutable snapshot of system power mode overlays and power plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerModeSnapshot {
    /// `true` when the machine has a physical battery; `false` on desktops.
    pub has_battery: bool,
    /// Current AC/DC power source (always `PluggedIn` when `!has_battery`).
    pub source: PowerSource,
    /// Configured power mode overlay for battery operation.
    pub battery_mode: PowerMode,
    /// Configured power mode overlay for plugged-in operation.
    pub plugged_in_mode: PowerMode,
    /// Effective power mode currently in effect on the active source.
    pub effective_mode: PowerMode,
    /// Whether the OS exposes power mode overlay APIs on this machine.
    pub overlay_supported: bool,
    /// Enumerated system power plans in stable display order.
    pub plans: Vec<PowerPlan>,
    /// Currently active power plan GUID, if known.
    pub active_plan: Option<Guid128>,
    /// `true` when at least one power query succeeded.
    pub available: bool,
}

impl Default for PowerModeSnapshot {
    fn default() -> Self {
        Self {
            has_battery: false,
            source: PowerSource::PluggedIn,
            battery_mode: PowerMode::Balanced,
            plugged_in_mode: PowerMode::Balanced,
            effective_mode: PowerMode::Balanced,
            overlay_supported: false,
            plans: Vec::new(),
            active_plan: None,
            available: false,
        }
    }
}

impl PowerModeSnapshot {
    /// Returns the configured mode for the given power source.
    #[must_use]
    pub const fn mode_for_source(&self, source: PowerSource) -> PowerMode {
        match source {
            PowerSource::OnBattery => self.battery_mode,
            PowerSource::PluggedIn => self.plugged_in_mode,
        }
    }

    /// Returns the mode currently reflected on the dock pill.
    #[must_use]
    pub const fn active_mode(&self) -> PowerMode {
        self.effective_mode
    }
}

/// Abstract platform backend for querying and mutating power modes and plans.
///
/// Tests inject a mock implementation so no real system power plan or mode is
/// ever modified during test runs.
pub trait PowerModeBackend: Send + Sync {
    fn snapshot(&self) -> PowerModeSnapshot;
    fn set_power_mode(&self, source: PowerSource, mode: PowerMode) -> Result<(), PowerModeError>;
    fn set_active_plan(&self, plan_id: Guid128) -> Result<(), PowerModeError>;
}

// --- Dynamic powrprof.dll overlay loader ---

type GetGuidFn = unsafe extern "system" fn(*mut GUID) -> u32;
type SetGuidPtrFn = unsafe extern "system" fn(*const GUID) -> u32;
type RegisterEffectiveFn = unsafe extern "system" fn(
    u32,
    EFFECTIVE_POWER_MODE_CALLBACK,
    *const c_void,
    *mut *mut c_void,
) -> i32;
type UnregisterEffectiveFn = unsafe extern "system" fn(*const c_void) -> i32;

struct PowrprofOverlayApi {
    get_user_ac: Option<GetGuidFn>,
    get_user_dc: Option<GetGuidFn>,
    set_user_ac: Option<SetGuidPtrFn>,
    set_user_dc: Option<SetGuidPtrFn>,
    get_effective_overlay: Option<GetGuidFn>,
    get_actual_overlay: Option<GetGuidFn>,
    set_active_overlay: Option<SetGuidPtrFn>,
    register_effective: Option<RegisterEffectiveFn>,
    unregister_effective: Option<UnregisterEffectiveFn>,
}

// SAFETY: Function pointers resolved from a process-lifetime system DLL are immutable
// and safe to call from any thread.
unsafe impl Send for PowrprofOverlayApi {}
unsafe impl Sync for PowrprofOverlayApi {}

impl PowrprofOverlayApi {
    fn load() -> &'static Self {
        static API: OnceLock<PowrprofOverlayApi> = OnceLock::new();
        API.get_or_init(|| {
            let dll = wide("powrprof.dll");
            // SAFETY: `dll` is a valid NUL-terminated UTF-16 string. The loaded
            // system DLL stays resident for the lifetime of the process.
            let module = unsafe {
                let existing = GetModuleHandleW(dll.as_ptr());
                if !existing.is_null() {
                    existing
                } else {
                    LoadLibraryW(dll.as_ptr())
                }
            };
            if module.is_null() {
                return Self {
                    get_user_ac: None,
                    get_user_dc: None,
                    set_user_ac: None,
                    set_user_dc: None,
                    get_effective_overlay: None,
                    get_actual_overlay: None,
                    set_active_overlay: None,
                    register_effective: None,
                    unregister_effective: None,
                };
            }

            // SAFETY: Each symbol name is NUL-terminated ASCII matching the documented
            // `powrprof.dll` stdcall/system ABI verified on both x64 and x86.
            unsafe {
                let resolve_get = |name: &std::ffi::CStr| -> Option<GetGuidFn> {
                    GetProcAddress(module, name.as_ptr().cast::<u8>())
                        .map(|f| std::mem::transmute::<_, GetGuidFn>(f))
                };
                let resolve_set = |name: &std::ffi::CStr| -> Option<SetGuidPtrFn> {
                    GetProcAddress(module, name.as_ptr().cast::<u8>())
                        .map(|f| std::mem::transmute::<_, SetGuidPtrFn>(f))
                };
                let register_effective = GetProcAddress(
                    module,
                    c"PowerRegisterForEffectivePowerModeNotifications"
                        .as_ptr()
                        .cast::<u8>(),
                )
                .map(|f| std::mem::transmute::<_, RegisterEffectiveFn>(f));
                let unregister_effective = GetProcAddress(
                    module,
                    c"PowerUnregisterFromEffectivePowerModeNotifications"
                        .as_ptr()
                        .cast::<u8>(),
                )
                .map(|f| std::mem::transmute::<_, UnregisterEffectiveFn>(f));

                Self {
                    get_user_ac: resolve_get(c"PowerGetUserConfiguredACPowerMode"),
                    get_user_dc: resolve_get(c"PowerGetUserConfiguredDCPowerMode"),
                    set_user_ac: resolve_set(c"PowerSetUserConfiguredACPowerMode"),
                    set_user_dc: resolve_set(c"PowerSetUserConfiguredDCPowerMode"),
                    get_effective_overlay: resolve_get(c"PowerGetEffectiveOverlayScheme"),
                    get_actual_overlay: resolve_get(c"PowerGetActualOverlayScheme"),
                    set_active_overlay: resolve_set(c"PowerSetActiveOverlayScheme"),
                    register_effective,
                    unregister_effective,
                }
            }
        })
    }

    fn call_get(func: Option<GetGuidFn>) -> Option<PowerMode> {
        let f = func?;
        let mut guid = GUID::from_u128(0);
        // SAFETY: `guid` is a valid aligned out-pointer for the system call.
        let rc = unsafe { f(&raw mut guid) };
        (rc == ERROR_SUCCESS).then(|| PowerMode::from_overlay_guid(Guid128::from_sys_guid(guid)))
    }

    fn can_set_overlay(&self) -> bool {
        self.set_user_ac.is_some()
            || self.set_user_dc.is_some()
            || self.set_active_overlay.is_some()
    }
}

/// Live OS backend backed by `powrprof.dll` and kernel power status APIs.
#[derive(Debug, Default)]
pub struct SystemPowerModeBackend;

impl SystemPowerModeBackend {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl PowerModeBackend for SystemPowerModeBackend {
    fn snapshot(&self) -> PowerModeSnapshot {
        let (status_ok, has_battery, source) = query_power_source();
        let api = PowrprofOverlayApi::load();

        let ac_from_api = PowrprofOverlayApi::call_get(api.get_user_ac);
        let dc_from_api = PowrprofOverlayApi::call_get(api.get_user_dc);
        let actual_overlay = PowrprofOverlayApi::call_get(api.get_actual_overlay);
        let effective_overlay = PowrprofOverlayApi::call_get(api.get_effective_overlay);

        let ac_from_reg =
            read_hklm_overlay_guid("ActiveOverlayAcPowerScheme").map(PowerMode::from_overlay_guid);
        let dc_from_reg =
            read_hklm_overlay_guid("ActiveOverlayDcPowerScheme").map(PowerMode::from_overlay_guid);

        let overlay_supported = ac_from_api.is_some()
            || dc_from_api.is_some()
            || actual_overlay.is_some()
            || effective_overlay.is_some()
            || api.can_set_overlay();

        let plugged_in_mode = ac_from_api
            .or(ac_from_reg)
            .or_else(|| {
                (source == PowerSource::PluggedIn)
                    .then(|| actual_overlay.or(effective_overlay))
                    .flatten()
            })
            .unwrap_or(PowerMode::Balanced);

        let battery_mode = dc_from_api
            .or(dc_from_reg)
            .or_else(|| {
                (source == PowerSource::OnBattery)
                    .then(|| actual_overlay.or(effective_overlay))
                    .flatten()
            })
            .unwrap_or(PowerMode::Balanced);

        let source_has_user_api = match source {
            PowerSource::PluggedIn => ac_from_api.is_some(),
            PowerSource::OnBattery => dc_from_api.is_some(),
        };
        let effective_mode = if source_has_user_api {
            match source {
                PowerSource::PluggedIn => plugged_in_mode,
                PowerSource::OnBattery => battery_mode,
            }
        } else {
            effective_overlay
                .or(actual_overlay)
                .unwrap_or(match source {
                    PowerSource::PluggedIn => plugged_in_mode,
                    PowerSource::OnBattery => battery_mode,
                })
        };

        let active_plan = query_active_plan();
        let plans = enumerate_plans(active_plan);
        let available =
            status_ok || overlay_supported || !plans.is_empty() || active_plan.is_some();

        PowerModeSnapshot {
            has_battery,
            source,
            battery_mode,
            plugged_in_mode,
            effective_mode,
            overlay_supported,
            plans,
            active_plan,
            available,
        }
    }

    fn set_power_mode(&self, source: PowerSource, mode: PowerMode) -> Result<(), PowerModeError> {
        let api = PowrprofOverlayApi::load();
        let guid = mode.to_overlay_guid().to_sys_guid();

        let per_source_fn = match source {
            PowerSource::PluggedIn => api.set_user_ac,
            PowerSource::OnBattery => api.set_user_dc,
        };
        if let Some(setter) = per_source_fn {
            // SAFETY: `guid` is a valid initialized `GUID` pointer for the duration of the call.
            let rc = unsafe { setter(&raw const guid) };
            if rc == ERROR_SUCCESS {
                return Ok(());
            }
            if rc == ERROR_ACCESS_DENIED {
                return Err(PowerModeError::AccessDenied);
            }
            if !matches!(
                rc,
                ERROR_NOT_SUPPORTED
                    | ERROR_FILE_NOT_FOUND
                    | ERROR_CALL_NOT_IMPLEMENTED
                    | ERROR_PROC_NOT_FOUND
            ) {
                return Err(PowerModeError::Failed(rc));
            }
        }

        // Fall back to the active-source overlay setter when per-source setters are absent.
        let (_, _, current_source) = query_power_source();
        if source != current_source {
            return Err(PowerModeError::Unavailable);
        }
        let Some(setter) = api.set_active_overlay else {
            return Err(PowerModeError::Unavailable);
        };
        // SAFETY: `guid` is a valid initialized `GUID` pointer (`PowerSetActiveOverlayScheme`
        // takes `*const GUID` on both x64 and x86).
        let rc = unsafe { setter(&raw const guid) };
        map_power_error(rc)
    }

    fn set_active_plan(&self, plan_id: Guid128) -> Result<(), PowerModeError> {
        let guid = plan_id.to_sys_guid();
        // SAFETY: `guid` is a valid `GUID` pointer; null root key selects the active user profile.
        let rc = unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &raw const guid) };
        map_power_error(rc)
    }
}

const fn map_power_error(rc: u32) -> Result<(), PowerModeError> {
    match rc {
        ERROR_SUCCESS => Ok(()),
        ERROR_ACCESS_DENIED => Err(PowerModeError::AccessDenied),
        ERROR_NOT_SUPPORTED
        | ERROR_FILE_NOT_FOUND
        | ERROR_CALL_NOT_IMPLEMENTED
        | ERROR_PROC_NOT_FOUND => Err(PowerModeError::Unavailable),
        other => Err(PowerModeError::Failed(other)),
    }
}

/// Parses raw `SYSTEM_POWER_STATUS` flags into `(has_battery, PowerSource)`.
#[must_use]
pub const fn parse_power_status_flags(ac_line_status: u8, battery_flag: u8) -> (bool, PowerSource) {
    // Bit 0x80 = no system battery; 0xFF = unknown status.
    let has_battery = (battery_flag & 0x80) == 0 && battery_flag != 0xFF;
    let source = if has_battery && ac_line_status == 0 {
        PowerSource::OnBattery
    } else {
        PowerSource::PluggedIn
    };
    (has_battery, source)
}

fn query_power_source() -> (bool, bool, PowerSource) {
    let mut sps: SYSTEM_POWER_STATUS = SYSTEM_POWER_STATUS {
        ACLineStatus: 0xFF,
        BatteryFlag: 0xFF,
        BatteryLifePercent: 0xFF,
        SystemStatusFlag: 0,
        BatteryLifeTime: u32::MAX,
        BatteryFullLifeTime: u32::MAX,
    };
    // SAFETY: `sps` is a valid mutable `SYSTEM_POWER_STATUS` out-pointer.
    let ok = unsafe { GetSystemPowerStatus(&raw mut sps) != 0 };
    if !ok {
        return (false, false, PowerSource::PluggedIn);
    }
    let (has_battery, source) = parse_power_status_flags(sps.ACLineStatus, sps.BatteryFlag);
    (true, has_battery, source)
}

/// Owns the fixed local allocation returned by PowerGetActiveScheme.
struct ActiveScheme(std::ptr::NonNull<GUID>);

impl ActiveScheme {
    fn id(&self) -> Option<Guid128> {
        let ptr = self.0.as_ptr();
        // SAFETY: the allocation is live until this guard is dropped.
        let bytes = unsafe { windows_sys::Win32::System::Memory::LocalSize(ptr.cast()) };
        if bytes < size_of::<GUID>() || !ptr.is_aligned() {
            return None;
        }
        // SAFETY: a successful query initializes one GUID. The checked allocation
        // is exclusively owned here. Only the copied value escapes this borrow.
        let scheme = unsafe { std::slice::from_raw_parts(ptr.cast_const(), 1) };
        scheme.first().copied().map(Guid128::from_sys_guid)
    }
}

impl Drop for ActiveScheme {
    fn drop(&mut self) {
        // SAFETY: PowerGetActiveScheme transfers one LocalFree allocation to us.
        unsafe {
            LocalFree(self.0.as_ptr().cast());
        }
    }
}

fn query_active_plan() -> Option<Guid128> {
    let mut ptr = std::ptr::null_mut();
    // SAFETY: the out parameter points to writable storage for one pointer.
    let rc = unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &raw mut ptr) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    ActiveScheme(std::ptr::NonNull::new(ptr)?).id()
}

fn decode_power_text(buf: &[u8], bytes: u32) -> Option<String> {
    let data = buf.get(..bytes as usize)?;
    let (pairs, remainder) = data.as_chunks::<2>();
    if pairs.is_empty() || !remainder.is_empty() {
        return None;
    }
    let units: Vec<_> = pairs
        .iter()
        .map(|p| u16::from_le_bytes(*p))
        .take_while(|&unit| unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn read_plan_friendly_name(guid: &GUID) -> Option<String> {
    let mut needed: u32 = 0;
    // SAFETY: First call queries the required byte length for the friendly name.
    let rc = unsafe {
        PowerReadFriendlyName(
            std::ptr::null_mut(),
            guid,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            &raw mut needed,
        )
    };
    if (rc != ERROR_SUCCESS && rc != ERROR_MORE_DATA) || needed == 0 || needed > 4096 {
        return None;
    }
    let mut buf = vec![0u8; needed as usize];
    // SAFETY: `buf` has at least `needed` writable bytes.
    let rc2 = unsafe {
        PowerReadFriendlyName(
            std::ptr::null_mut(),
            guid,
            std::ptr::null(),
            std::ptr::null(),
            buf.as_mut_ptr(),
            &raw mut needed,
        )
    };
    if rc2 != ERROR_SUCCESS {
        return None;
    }
    decode_power_text(&buf, needed)
}

fn enumerate_plans(active_plan: Option<Guid128>) -> Vec<PowerPlan> {
    let mut seen = std::collections::HashSet::new();
    let mut plans = Vec::new();
    for index in 0..u32::MAX {
        let mut raw_guid = GUID::from_u128(0);
        let mut size = size_of::<GUID>() as u32;
        // SAFETY: `raw_guid` is large enough for one `GUID` (`size_of::<GUID>()`).
        let rc = unsafe {
            PowerEnumerate(
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                ACCESS_SCHEME,
                index,
                (&raw mut raw_guid).cast::<u8>(),
                &raw mut size,
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc != ERROR_SUCCESS {
            return Vec::new();
        }
        if size as usize != size_of::<GUID>() {
            continue;
        }
        let id = Guid128::from_sys_guid(raw_guid);
        if !seen.insert(id) {
            continue;
        }
        let name = read_plan_friendly_name(&raw_guid).unwrap_or_else(|| id.to_string());
        plans.push(PowerPlan {
            id,
            name,
            is_active: active_plan == Some(id),
        });
    }

    if let Some(active) = active_plan
        && !plans.iter().any(|p| p.id == active)
    {
        let raw = active.to_sys_guid();
        let name = read_plan_friendly_name(&raw).unwrap_or_else(|| active.to_string());
        plans.push(PowerPlan {
            id: active,
            name,
            is_active: true,
        });
    }

    sort_plans(&mut plans);
    plans
}

/// Deterministic display ordering: standard plans in energy-to-performance order,
/// followed by custom/OEM plans alphabetically.
pub fn sort_plans(plans: &mut [PowerPlan]) {
    fn rank(id: Guid128) -> u8 {
        if id == GUID_PLAN_POWER_SAVER {
            0
        } else if id == GUID_PLAN_BALANCED {
            1
        } else if id == GUID_PLAN_HIGH_PERFORMANCE {
            2
        } else if id == GUID_PLAN_ULTIMATE_PERFORMANCE {
            3
        } else {
            4
        }
    }
    plans.sort_by(|a, b| {
        rank(a.id)
            .cmp(&rank(b.id))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.data1.cmp(&b.id.data1))
            .then_with(|| a.id.data2.cmp(&b.id.data2))
            .then_with(|| a.id.data3.cmp(&b.id.data3))
            .then_with(|| a.id.data4.cmp(&b.id.data4))
    });
}

fn read_hklm_overlay_guid(value_name: &str) -> Option<Guid128> {
    let subkey = wide(r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes");
    let name = wide(value_name);
    let mut key = std::ptr::null_mut();
    // SAFETY: Read-only query of a standard system registry key; closed before returning.
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            KEY_READ,
            &raw mut key,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let mut kind: u32 = 0;
        let mut bytes: u32 = 0;
        let probe = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut kind,
            std::ptr::null_mut(),
            &raw mut bytes,
        );
        if (probe != ERROR_SUCCESS && probe != ERROR_MORE_DATA)
            || kind != REG_SZ
            || bytes == 0
            || bytes > 512
        {
            let _ = RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; bytes as usize];
        let rc = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut kind,
            buf.as_mut_ptr(),
            &raw mut bytes,
        );
        let _ = RegCloseKey(key);
        if rc != ERROR_SUCCESS {
            return None;
        }
        if kind != REG_SZ {
            return None;
        }
        let text = decode_power_text(&buf, bytes)?;
        Guid128::parse_str(&text)
    }
}

// --- Live event-driven power notifications (zero polling) ---

/// Returns `true` when `guid` is one of the watched power-setting notification GUIDs.
#[must_use]
pub fn is_power_setting_guid(guid: Guid128) -> bool {
    WATCHED_SETTING_GUIDS.contains(&guid)
}

/// Checks whether a `WM_POWERBROADCAST` message indicates a power mode, active plan,
/// energy saver, or AC/DC power source change.
#[must_use]
pub fn is_power_mode_broadcast(wparam: usize, lparam: isize) -> bool {
    let event = u32::try_from(wparam).unwrap_or(0);
    if event == PBT_APMPOWERSTATUSCHANGE {
        return true;
    }
    if event == PBT_POWERSETTINGCHANGE && lparam != 0 {
        // SAFETY: For `PBT_POWERSETTINGCHANGE`, `lparam` points to a valid
        // `POWERBROADCAST_SETTING` struct for the duration of the message handler.
        let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
        let guid = Guid128::from_sys_guid(setting.PowerSetting);
        return is_power_setting_guid(guid);
    }
    false
}

struct EffectiveModeSignal {
    hwnd: isize,
    notify_msg: u32,
    armed: AtomicBool,
    pending: AtomicBool,
    on_notify: Option<Arc<dyn Fn() + Send + Sync>>,
}

unsafe extern "system" fn effective_mode_callback(
    _mode: EFFECTIVE_POWER_MODE,
    context: *const c_void,
) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` points to the heap-allocated `EffectiveModeSignal` owned by
    // `PowerModeWatcher`, which unregisters this callback before freeing the signal.
    let signal = unsafe { &*context.cast::<EffectiveModeSignal>() };
    if !signal.armed.load(Ordering::Acquire) {
        return;
    }
    if !signal.pending.swap(true, Ordering::AcqRel) {
        // SAFETY: `PostMessageW` is thread-safe; a destroyed window simply fails harmlessly.
        unsafe {
            let _ = PostMessageW(signal.hwnd as HWND, signal.notify_msg, 0, 0);
        }
    }
    if let Some(cb) = &signal.on_notify {
        cb();
    }
}

/// RAII registration for live OS power-setting and effective-power-mode notifications.
///
/// Delivers zero wakeups while idle. Must be created and dropped on the owning UI thread.
pub struct PowerModeWatcher {
    setting_handles: Vec<HPOWERNOTIFY>,
    effective_handle: *mut c_void,
    signal_ptr: *mut EffectiveModeSignal,
}

impl PowerModeWatcher {
    /// Registers power setting notifications on `hwnd` and effective power mode callbacks
    /// posting coalesced `notify_msg` messages (plus optional `on_notify` wakeup callback).
    #[must_use]
    pub fn start(
        hwnd: usize,
        notify_msg: u32,
        on_notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Option<Self> {
        if hwnd == 0 {
            return None;
        }
        let mut setting_handles = Vec::with_capacity(WATCHED_SETTING_GUIDS.len());
        for guid in WATCHED_SETTING_GUIDS {
            let sys_guid = guid.to_sys_guid();
            // SAFETY: `hwnd` is a live top-level window handle and `sys_guid` is valid.
            let handle = unsafe {
                RegisterPowerSettingNotification(
                    hwnd as HANDLE,
                    &raw const sys_guid,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            };
            if handle != 0 {
                setting_handles.push(handle);
            }
        }

        let api = PowrprofOverlayApi::load();
        let mut effective_handle: *mut c_void = std::ptr::null_mut();
        let mut signal_ptr: *mut EffectiveModeSignal = std::ptr::null_mut();

        if let (Some(register), Some(_unregister)) =
            (api.register_effective, api.unregister_effective)
        {
            let boxed = Box::new(EffectiveModeSignal {
                hwnd: hwnd as isize,
                notify_msg,
                armed: AtomicBool::new(false),
                pending: AtomicBool::new(false),
                on_notify,
            });
            let raw_signal = Box::into_raw(boxed);
            // SAFETY: `raw_signal` remains alive until after `unregister_effective` completes.
            let hr = unsafe {
                let mut h = register(
                    EFFECTIVE_POWER_MODE_V2,
                    Some(effective_mode_callback),
                    raw_signal.cast::<c_void>(),
                    &raw mut effective_handle,
                );
                if h < 0 {
                    effective_handle = std::ptr::null_mut();
                    h = register(
                        EFFECTIVE_POWER_MODE_V1,
                        Some(effective_mode_callback),
                        raw_signal.cast::<c_void>(),
                        &raw mut effective_handle,
                    );
                }
                h
            };
            if hr >= 0 && !effective_handle.is_null() {
                signal_ptr = raw_signal;
                // Ignore the synchronous initial callback fired during registration,
                // then arm notifications for every subsequent external change.
                // SAFETY: `signal_ptr` is valid and owned by `Self`.
                unsafe {
                    (*signal_ptr).armed.store(true, Ordering::Release);
                }
            } else {
                // SAFETY: Registration failed, so no callback holds `raw_signal`.
                unsafe {
                    drop(Box::from_raw(raw_signal));
                }
                effective_handle = std::ptr::null_mut();
            }
        }

        if setting_handles.is_empty() && effective_handle.is_null() {
            return None;
        }

        Some(Self {
            setting_handles,
            effective_handle,
            signal_ptr,
        })
    }

    /// Clears the coalesced effective-mode notification flag, returning whether one was queued.
    pub fn take_pending(&self) -> bool {
        if self.signal_ptr.is_null() {
            return false;
        }
        // SAFETY: `signal_ptr` stays valid for the lifetime of `Self`.
        unsafe { (*self.signal_ptr).pending.swap(false, Ordering::AcqRel) }
    }
}

impl Drop for PowerModeWatcher {
    fn drop(&mut self) {
        // SAFETY: the watcher owns the registered context until callbacks drain.
        if let Some(signal) = unsafe { self.signal_ptr.as_ref() } {
            signal.armed.store(false, Ordering::Release);
        }
        // If unregister fails the OS may still invoke the callback. Keep its
        // disarmed context alive in that case, even after the watcher is gone.
        if !self.effective_handle.is_null()
            && let Some(unregister) = PowrprofOverlayApi::load().unregister_effective
            // SAFETY: this is the live handle returned by registration.
            && unsafe { unregister(self.effective_handle.cast_const()) } >= 0
            && !self.signal_ptr.is_null()
        {
            // SAFETY: successful unregistration drains callbacks, returning
            // exclusive ownership of the original Box to this watcher.
            unsafe { drop(Box::from_raw(self.signal_ptr)) };
        }
        for handle in self.setting_handles.drain(..) {
            // SAFETY: Each handle came from `RegisterPowerSettingNotification`.
            unsafe {
                let _ = UnregisterPowerSettingNotification(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_guid_round_trips_all_modes() {
        for mode in PowerMode::ALL {
            let guid = mode.to_overlay_guid();
            assert_eq!(PowerMode::from_overlay_guid(guid), mode);
        }
        assert_eq!(
            PowerMode::from_overlay_guid(GUID_POWER_MODE_LEGACY_PERFORMANCE),
            PowerMode::BestPerformance
        );
        assert_eq!(
            PowerMode::from_overlay_guid(GUID_PLAN_BALANCED),
            PowerMode::Balanced
        );
    }

    #[test]
    fn active_scheme_copies_the_guid_before_releasing_the_allocation() {
        use windows_sys::Win32::System::Memory::{LMEM_FIXED, LocalAlloc};
        let id = {
            // SAFETY: allocate and initialize a fixed local GUID just as the API does.
            let ptr = unsafe { LocalAlloc(LMEM_FIXED, size_of::<GUID>()) }.cast::<GUID>();
            let scheme = ActiveScheme(std::ptr::NonNull::new(ptr).unwrap());
            // SAFETY: the live fixed allocation holds exactly one GUID.
            unsafe { ptr.write(GUID_PLAN_BALANCED.to_sys_guid()) };
            scheme.id()
        };
        assert_eq!(id, Some(GUID_PLAN_BALANCED));
    }

    #[test]
    fn power_text_checks_the_returned_length_before_decoding() {
        let data = [65, 0, 0, 0, 66, 0];
        assert_eq!(decode_power_text(&data, 6).as_deref(), Some("A"));
        assert_eq!(decode_power_text(&data, 2).as_deref(), Some("A"));
        for bytes in [0, 1, 3, 8, u32::MAX] {
            assert_eq!(decode_power_text(&data, bytes), None);
        }
    }

    #[test]
    fn parses_braced_and_plain_guids() {
        let parsed = Guid128::parse_str("{961cc777-2547-4f9d-8174-7d86181b8a7a}").unwrap();
        assert_eq!(parsed, GUID_POWER_MODE_BEST_EFFICIENCY);
        let plain = Guid128::parse_str("ded574b5-45a0-4f42-8737-46345c09c238").unwrap();
        assert_eq!(plain, GUID_POWER_MODE_BEST_PERFORMANCE);
        assert_eq!(plain.to_string(), "ded574b5-45a0-4f42-8737-46345c09c238");
        assert!(Guid128::parse_str("not-a-guid").is_none());
        assert!(Guid128::parse_str("00000000-0000-0000-a\u{20ac}-000000000000").is_none());
    }

    #[test]
    fn power_status_flags_distinguish_desktop_and_battery() {
        // Desktop with no battery (BatteryFlag = 0x80).
        assert_eq!(
            parse_power_status_flags(1, 0x80),
            (false, PowerSource::PluggedIn)
        );
        // Desktop reporting unknown battery status (0xFF).
        assert_eq!(
            parse_power_status_flags(0xFF, 0xFF),
            (false, PowerSource::PluggedIn)
        );
        // Laptop unplugged.
        assert_eq!(
            parse_power_status_flags(0, 1),
            (true, PowerSource::OnBattery)
        );
        // Laptop plugged in & charging.
        assert_eq!(
            parse_power_status_flags(1, 9),
            (true, PowerSource::PluggedIn)
        );
    }

    #[test]
    fn sorts_standard_plans_before_custom_plans() {
        let custom_b = Guid128::from_parts(2, 0, 0, [0; 8]);
        let custom_a = Guid128::from_parts(1, 0, 0, [0; 8]);
        let mut plans = vec![
            PowerPlan {
                id: custom_b,
                name: "Studio Quiet".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_ULTIMATE_PERFORMANCE,
                name: "Ultimate Performance".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_BALANCED,
                name: "Balanced".into(),
                is_active: true,
            },
            PowerPlan {
                id: custom_a,
                name: "Gaming Custom".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_POWER_SAVER,
                name: "Power saver".into(),
                is_active: false,
            },
        ];
        sort_plans(&mut plans);
        let ids: Vec<Guid128> = plans.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            vec![
                GUID_PLAN_POWER_SAVER,
                GUID_PLAN_BALANCED,
                GUID_PLAN_ULTIMATE_PERFORMANCE,
                custom_a,
                custom_b,
            ]
        );
    }

    #[test]
    fn power_setting_broadcast_matching_filters_guids() {
        assert!(is_power_mode_broadcast(
            PBT_APMPOWERSTATUSCHANGE as usize,
            0
        ));
        assert!(!is_power_mode_broadcast(PBT_POWERSETTINGCHANGE as usize, 0));
        assert!(is_power_setting_guid(GUID_ACTIVE_POWERSCHEME));
        assert!(is_power_setting_guid(GUID_ACDC_POWER_SOURCE));
        assert!(is_power_setting_guid(GUID_ENERGY_SAVER_STATUS));
        assert!(!is_power_setting_guid(GUID_PLAN_BALANCED));
    }

    #[test]
    fn effective_mode_mapping_covers_all_os_values() {
        assert_eq!(PowerMode::from_effective_mode(0), PowerMode::BestEfficiency);
        assert_eq!(PowerMode::from_effective_mode(1), PowerMode::BestEfficiency);
        assert_eq!(PowerMode::from_effective_mode(2), PowerMode::Balanced);
        assert_eq!(
            PowerMode::from_effective_mode(3),
            PowerMode::BestPerformance
        );
        assert_eq!(
            PowerMode::from_effective_mode(4),
            PowerMode::BestPerformance
        );
        assert_eq!(
            PowerMode::from_effective_mode(5),
            PowerMode::BestPerformance
        );
    }
}
