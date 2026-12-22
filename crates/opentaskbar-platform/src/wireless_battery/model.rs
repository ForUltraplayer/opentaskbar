#![allow(clippy::duration_suboptimal_units)]
use crate::wireless_battery::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BatterySource {
    XInput,
    LogitechHidPlusPlus,
    RazerHid,
    SteelSeriesHid,
    StandardHid,
    BluetoothGatt,
    AsusRogHid,
    CorsairHid,
    GamepadHid,
    HyperXHid,
    CompxAtkVxe,
    Keyboard24gHid,
    // additions (passive / loopback providers).
    Bluetooth,
    SteelSeriesGg,
    LogitechGHub,
}

/// All providers served by `run_probe`. `read_all` polls every one of them;
/// keeping the list next to the enum prevents new variants from being silently
/// left out of live discovery (they would otherwise only come from disk cache).
pub const ALL_SOURCES: [BatterySource; 15] = [
    BatterySource::SteelSeriesHid,
    BatterySource::LogitechHidPlusPlus,
    BatterySource::RazerHid,
    BatterySource::XInput,
    BatterySource::StandardHid,
    BatterySource::Bluetooth,
    BatterySource::BluetoothGatt,
    BatterySource::AsusRogHid,
    BatterySource::CorsairHid,
    BatterySource::GamepadHid,
    BatterySource::HyperXHid,
    BatterySource::CompxAtkVxe,
    BatterySource::Keyboard24gHid,
    BatterySource::LogitechGHub,
    BatterySource::SteelSeriesGg,
];

impl BatterySource {
    /// Widget etiketi (`WirelessDeviceReading.GetSourceLabel` karşılığı).
    pub fn label(self) -> &'static str {
        match self {
            Self::XInput => "XInput",
            Self::LogitechHidPlusPlus => "HID++",
            Self::RazerHid => "Razer",
            Self::SteelSeriesHid => "SteelSeries",
            Self::StandardHid => "HID",
            Self::BluetoothGatt => "BLE GATT",
            Self::AsusRogHid => "ROG",
            Self::CorsairHid => "Corsair",
            Self::GamepadHid => "Gamepad",
            Self::HyperXHid => "HyperX",
            Self::CompxAtkVxe => "ATK/VXE",
            Self::Keyboard24gHid => "2.4G",
            Self::Bluetooth => "Bluetooth",
            Self::SteelSeriesGg => "SteelSeries",
            Self::LogitechGHub => "HID++",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WirelessDeviceKind {
    Mouse,
    Keyboard,
    Headphones,
    Gamepad,
    #[default]
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WirelessReading {
    /// VID:PID:serial tabanlı, sağlayıcı önekli kararlı kimlik.
    pub id: String,
    pub name: String,
    /// 0.0 ..= 1.0 aralığında pil seviyesi.
    pub level_01: f32,
    pub sampled_at: Instant,
    pub is_connected: bool,
    pub is_charging: bool,
    pub source: BatterySource,
    pub stale: bool,
    pub device_kind: WirelessDeviceKind,
    /// Optional secondary / spare dock battery (e.g. SteelSeries Arctis Nova Pro / Arctis Pro).
    pub secondary_level: Option<f32>,
}

impl WirelessReading {
    pub fn level_percent(&self) -> u8 {
        (self.level_01 * 100.0).round().clamp(0.0, 100.0) as u8
    }

    /// `None` when the charge is unknown (`level_01 < 0`, the `-1` cache sentinel); an
    /// unknown level must never be presented as `0%`.
    pub fn level_percent_opt(&self) -> Option<u8> {
        (self.level_01.is_finite() && self.level_01 >= 0.0).then(|| self.level_percent())
    }
}

pub const PROVIDER_TIMEOUT: Duration = Duration::from_millis(1200);
pub const STALE_WINDOW: Duration = Duration::from_secs(30 * 60);

// ---------------------------------------------------------------------------
// Win32 FFI — kernel32 / setupapi / hid / advapi32
// ---------------------------------------------------------------------------

pub type Handle = isize;
pub const INVALID_HANDLE: Handle = -1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Guid {
    pub(crate) data1: u32,
    pub(crate) data2: u16,
    pub(crate) data3: u16,
    pub(crate) data4: [u8; 8],
}

pub const HID_CLASS_GUID: Guid = Guid {
    data1: 0x4D1E_55B2,
    data2: 0xF16F,
    data3: 0x11CF,
    data4: [0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DevPropKey {
    pub(crate) fmtid: Guid,
    pub(crate) pid: u32,
}

#[repr(C)]
#[cfg_attr(target_arch = "x86", repr(packed(1)))]
pub struct SpDevinfoData {
    pub(crate) cb_size: u32,
    pub(crate) class_guid: Guid,
    pub(crate) dev_inst: u32,
    pub(crate) reserved: usize,
}

/// `DEVPKEY_Bluetooth_Battery`: `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2`.
pub const DEVPKEY_BLUETOOTH_BATTERY: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x104E_A319,
        data2: 0x6EE2,
        data3: 0x4701,
        data4: [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
    },
    pid: 2,
};

/// `PKEY_Devices_BatteryLife`: `{49CD1F76-5626-4B17-A4E8-18B4AA1A2213}, 10`.
pub const DEVPKEY_DEVICE_BATTERY_LIFE: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x49CD_1F76,
        data2: 0x5626,
        data3: 0x4B17,
        data4: [0xA4, 0xE8, 0x18, 0xB4, 0xAA, 0x1A, 0x22, 0x13],
    },
    pid: 10,
};

/// `PKEY_Devices_BatteryPlusCharging`: `{49CD1F76-5626-4B17-A4E8-18B4AA1A2213}, 22`.
pub const DEVPKEY_DEVICE_BATTERY_PLUS_CHARGING: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x49CD_1F76,
        data2: 0x5626,
        data3: 0x4B17,
        data4: [0xA4, 0xE8, 0x18, 0xB4, 0xAA, 0x1A, 0x22, 0x13],
    },
    pid: 22,
};

/// Bluetooth device address property: `{2BD67D8B-8BEB-48D5-87E0-6CDA3428040A}, 1`.
pub const DEVPKEY_BLUETOOTH_DEVICE_ADDRESS: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD6_7D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 1,
};

/// Bluetooth PnP vendor ID property: `{2BD67D8B-8BEB-48D5-87E0-6CDA3428040A}, 7`.
pub const DEVPKEY_BLUETOOTH_VENDOR_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD6_7D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 7,
};

/// Bluetooth PnP product ID property: `{2BD67D8B-8BEB-48D5-87E0-6CDA3428040A}, 8`.
pub const DEVPKEY_BLUETOOTH_PRODUCT_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD6_7D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 8,
};

/// Bluetooth Class of Device property: `{2BD67D8B-8BEB-48D5-87E0-6CDA3428040A}, 10`.
pub const DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD6_7D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 10,
};

/// `DEVPKEY_Device_ClassGuid`: `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 10`.
pub const DEVPKEY_DEVICE_CLASS_GUID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 10,
};

/// `DEVPKEY_Device_IsPresent`: `{540B947E-8B40-45BC-A8A2-6A0B894CBDA2}, 5`.
pub const DEVPKEY_DEVICE_IS_PRESENT: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x540B_947E,
        data2: 0x8B40,
        data3: 0x45BC,
        data4: [0xA8, 0xA2, 0x6A, 0x0B, 0x89, 0x4C, 0xBD, 0xA2],
    },
    pid: 5,
};

/// `DEVPKEY_Device_IsConnected`: `{83DA6326-97A6-4088-9453-A1923F573B29}, 15`. Unlike
/// `IsPresent` (a paired Bluetooth device stays "present" while switched off), this is the
/// physical link state.
pub const DEVPKEY_DEVICE_IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x83DA_6326,
        data2: 0x97A6,
        data3: 0x4088,
        data4: [0x94, 0x53, 0xA1, 0x92, 0x3F, 0x57, 0x3B, 0x29],
    },
    pid: 15,
};

/// `DEVPKEY_Device_ContainerId`: `{8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C}, 2` — one GUID per
/// physical device, shared by all of its PnP functions / HID collections.
pub const DEVPKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x8C7E_D206,
        data2: 0x3F8A,
        data3: 0x4827,
        data4: [0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C],
    },
    pid: 2,
};

/// The container every built-in (non-removable) device shares; it is not a physical identity.
pub const LOCAL_MACHINE_CONTAINER: &str = "00000000-0000-0000-FFFF-FFFFFFFFFFFF";

/// `DEVPKEY_Device_FriendlyName`: `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 14`.
pub const DEVPKEY_DEVICE_FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

/// `DEVPKEY_Device_DeviceDesc`: `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 2`.
pub const DEVPKEY_DEVICE_DESC: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 2,
};

/// `DEVPKEY_Device_InstanceId`: `{78C34FC8-104A-4ACA-9EA4-524D52996E57}, 256`.
pub const DEVPKEY_DEVICE_INSTANCE_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x78C3_4FC8,
        data2: 0x104A,
        data3: 0x4ACA,
        data4: [0x9E, 0xA4, 0x52, 0x4D, 0x52, 0x99, 0x6E, 0x57],
    },
    pid: 256,
};

#[repr(C)]
pub struct SpDeviceInterfaceData {
    pub(crate) cb_size: u32,
    pub(crate) interface_class_guid: Guid,
    pub(crate) flags: u32,
    pub(crate) reserved: isize,
}

#[repr(C)]
#[derive(Default)]
pub struct HiddAttributes {
    pub(crate) size: u32,
    pub(crate) vendor_id: u16,
    pub(crate) product_id: u16,
    pub(crate) version_number: u16,
}

#[repr(C)]
pub struct HidpCaps {
    pub(crate) usage: u16,
    pub(crate) usage_page: u16,
    pub(crate) input_report_byte_length: u16,
    pub(crate) output_report_byte_length: u16,
    pub(crate) feature_report_byte_length: u16,
    pub(crate) reserved: [u16; 17],
    pub(crate) number_link_collection_nodes: u16,
    pub(crate) number_input_button_caps: u16,
    pub(crate) number_input_value_caps: u16,
    pub(crate) number_input_data_indices: u16,
    pub(crate) number_output_button_caps: u16,
    pub(crate) number_output_value_caps: u16,
    pub(crate) number_output_data_indices: u16,
    pub(crate) number_feature_button_caps: u16,
    pub(crate) number_feature_value_caps: u16,
    pub(crate) number_feature_data_indices: u16,
}

#[repr(C)]
pub struct HidpValueCaps {
    pub(crate) usage_page: u16,
    pub(crate) report_id: u8,
    pub(crate) is_alias: u8,
    pub(crate) bit_field: u16,
    pub(crate) link_collection: u16,
    pub(crate) link_usage: u16,
    pub(crate) link_usage_page: u16,
    pub(crate) is_range: u8,
    pub(crate) is_string_range: u8,
    pub(crate) is_designator_range: u8,
    pub(crate) is_absolute: u8,
    pub(crate) has_null: u8,
    pub(crate) reserved: u8,
    pub(crate) bit_size: u16,
    pub(crate) report_count: u16,
    pub(crate) reserved2: [u16; 5],
    pub(crate) units_exp: u32,
    pub(crate) units: u32,
    pub(crate) logical_min: i32,
    pub(crate) logical_max: i32,
    pub(crate) physical_min: i32,
    pub(crate) physical_max: i32,
    pub(crate) usage_or_usage_min: u16,
    pub(crate) usage_max: u16,
    pub(crate) string_min: u16,
    pub(crate) string_max: u16,
    pub(crate) designator_min: u16,
    pub(crate) designator_max: u16,
    pub(crate) data_index_min: u16,
    pub(crate) data_index_max: u16,
}

#[repr(C)]
pub struct Overlapped {
    pub(crate) internal: isize,
    pub(crate) internal_high: isize,
    pub(crate) offset: u32,
    pub(crate) offset_high: u32,
    pub(crate) h_event: Handle,
}

pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const FILE_SHARE_READ: u32 = 0x1;
pub const FILE_SHARE_WRITE: u32 = 0x2;
pub const OPEN_EXISTING: u32 = 3;
pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
pub const DIGCF_PRESENT: u32 = 0x2;
pub const DIGCF_ALLCLASSES: u32 = 0x4;
pub const DIGCF_DEVICEINTERFACE: u32 = 0x10;
pub const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
pub const DEVPROP_TYPE_UINT16: u32 = 0x0000_0005;
pub const DEVPROP_TYPE_UINT32: u32 = 0x0000_0007;
pub const DEVPROP_TYPE_GUID: u32 = 0x0000_000D;
pub const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
pub const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;
pub const ERROR_IO_PENDING: u32 = 997;
pub const ERROR_IO_INCOMPLETE: u32 = 996;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const WAIT_FAILED: u32 = u32::MAX;
pub const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
pub const HIDP_INPUT: u32 = 0;
pub const HIDP_FEATURE: u32 = 2;
pub const HKEY_CURRENT_USER: Handle = 0x8000_0001u32 as i32 as isize;
pub const HKEY_LOCAL_MACHINE: Handle = 0x8000_0002u32 as i32 as isize;
pub const KEY_READ: u32 = 0x2_0019;
pub const REG_SZ: u32 = 1;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *const c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: Handle,
    ) -> Handle;
    pub fn CloseHandle(handle: Handle) -> i32;
    pub fn CreateEventW(
        lp_event_attributes: *const c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> Handle;
    pub fn SetEvent(handle: Handle) -> i32;
    pub fn ResetEvent(handle: Handle) -> i32;
    pub fn WaitForSingleObject(handle: Handle, dw_milliseconds: u32) -> u32;
    pub fn WaitForMultipleObjects(
        n_count: u32,
        lp_handles: *const Handle,
        b_wait_all: i32,
        dw_milliseconds: u32,
    ) -> u32;
    pub fn CancelIoEx(handle: Handle, lp_overlapped: *const Overlapped) -> i32;
    pub fn GetOverlappedResult(
        handle: Handle,
        lp_overlapped: *const Overlapped,
        lp_transferred: *mut u32,
        b_wait: i32,
    ) -> i32;
    pub fn ReadFile(
        handle: Handle,
        lp_buffer: *mut u8,
        n_bytes_to_read: u32,
        lp_bytes_read: *mut u32,
        lp_overlapped: *mut Overlapped,
    ) -> i32;
    pub fn WriteFile(
        handle: Handle,
        lp_buffer: *const u8,
        n_bytes_to_write: u32,
        lp_bytes_written: *mut u32,
        lp_overlapped: *mut Overlapped,
    ) -> i32;
    pub fn GetLastError() -> u32;
    // Local kernel32 aliases for the dynamic XInput loader. These intentionally coexist with
    // the windows_sys declarations in `platform::radio` (different signatures at each call site).
    #[allow(clashing_extern_declarations)]
    pub fn LoadLibraryExW(
        lp_lib_file_name: *const u16,
        h_file: *mut core::ffi::c_void,
        dw_flags: u32,
    ) -> Handle;
    #[allow(clashing_extern_declarations)]
    #[link_name = "GetProcAddress"]
    pub fn GetProcAddressWb(h_module: Handle, lp_proc_name: *const u8) -> *const c_void;
    pub fn FreeLibrary(h_module: Handle) -> i32;
    pub fn Sleep(dw_milliseconds: u32);
}

#[link(name = "setupapi")]
unsafe extern "system" {
    pub fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        hwnd_parent: Handle,
        flags: u32,
    ) -> Handle;
    pub fn SetupDiEnumDeviceInterfaces(
        info_set: Handle,
        device_info_data: *const c_void,
        interface_class_guid: *const Guid,
        member_index: u32,
        device_interface_data: *mut SpDeviceInterfaceData,
    ) -> i32;
    pub fn SetupDiGetDeviceInterfaceDetailW(
        info_set: Handle,
        device_interface_data: *const SpDeviceInterfaceData,
        detail_data: *mut u8,
        detail_data_size: u32,
        required_size: *mut u32,
        device_info_data: *mut c_void,
    ) -> i32;
    pub fn SetupDiEnumDeviceInfo(
        info_set: Handle,
        member_index: u32,
        device_info_data: *mut SpDevinfoData,
    ) -> i32;
    pub fn SetupDiGetDevicePropertyW(
        info_set: Handle,
        device_info_data: *const SpDevinfoData,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
        flags: u32,
    ) -> i32;
    pub fn SetupDiDestroyDeviceInfoList(info_set: Handle) -> i32;
}

// Every `HidD_*` export returns the Win32 `BOOLEAN` (an 8-bit `u8`), not a 32-bit `BOOL`:
// declaring them as `i32` would read undefined upper register bits as "success".
// `HidP_*` functions return a 32-bit `NTSTATUS`.
#[link(name = "hid")]
unsafe extern "system" {
    pub fn HidD_GetHidGuid(hid_guid: *mut Guid);
    pub fn HidD_GetAttributes(handle: Handle, attributes: *mut HiddAttributes) -> u8;
    pub fn HidD_GetPreparsedData(handle: Handle, preparsed_data: *mut isize) -> u8;
    pub fn HidD_FreePreparsedData(preparsed_data: isize) -> u8;
    pub fn HidP_GetCaps(preparsed_data: isize, capabilities: *mut HidpCaps) -> i32;
    pub fn HidP_GetValueCaps(
        report_type: u32,
        value_caps: *mut HidpValueCaps,
        value_caps_length: *mut u16,
        preparsed_data: isize,
    ) -> i32;
    pub fn HidP_GetUsageValue(
        report_type: u32,
        usage_page: u16,
        link_collection: u16,
        usage: u16,
        usage_value: *mut u32,
        preparsed_data: isize,
        report_buffer: *const u8,
        report_length: u32,
    ) -> i32;
    pub fn HidD_GetProductString(handle: Handle, buffer: *mut u8, buffer_length: u32) -> u8;
    pub fn HidD_GetSerialNumberString(handle: Handle, buffer: *mut u8, buffer_length: u32) -> u8;
    pub fn HidD_FlushQueue(handle: Handle) -> u8;
    pub fn HidD_GetFeature(handle: Handle, report_buffer: *mut u8, report_buffer_length: u32)
    -> u8;
    pub fn HidD_SetFeature(
        handle: Handle,
        report_buffer: *const u8,
        report_buffer_length: u32,
    ) -> u8;
    pub fn HidD_GetInputReport(
        handle: Handle,
        report_buffer: *mut u8,
        report_buffer_length: u32,
    ) -> u8;
    pub fn HidD_SetOutputReport(
        handle: Handle,
        report_buffer: *const u8,
        report_buffer_length: u32,
    ) -> u8;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn RegOpenKeyExW(
        key: Handle,
        sub_key: *const u16,
        options: u32,
        desired_access: u32,
        result: *mut Handle,
    ) -> i32;
    pub fn RegCloseKey(key: Handle) -> i32;
    pub fn RegEnumKeyExW(
        key: Handle,
        index: u32,
        name: *mut u16,
        name_size: *mut u32,
        reserved: *mut u32,
        class_name: *mut u16,
        class_name_size: *mut u32,
        last_write_time: *mut c_void,
    ) -> i32;
    pub fn RegQueryValueExW(
        key: Handle,
        value_name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        data_size: *mut u32,
    ) -> i32;
}

// ---------------------------------------------------------------------------
// Küçük yardımcılar (saf wrapper'lar)
// ---------------------------------------------------------------------------

// ============================================================================
// pure vendor report parsers + aggregator / diagnostics.
// ============================================================================

impl BatterySource {
    /// Measurement provenance rank; lower wins when two providers report the same physical
    /// battery (after "verified live connection" and "not stale"):
    /// 0 = live over-the-air / verified direct vendor exchange (uncached BLE GATT, vendor
    ///     HID protocols), 1 = descriptor-driven standard HID usage, 2 = live vendor
    ///     software daemon (G HUB / SteelSeries GG), 3 = Windows PnP
    ///     `DEVPKEY_Bluetooth_Battery` (stack-cached), 4 = coarse 4-state XInput.
    pub fn priority(self) -> u8 {
        match self {
            Self::BluetoothGatt
            | Self::SteelSeriesHid
            | Self::CompxAtkVxe
            | Self::LogitechHidPlusPlus
            | Self::RazerHid
            | Self::HyperXHid
            | Self::CorsairHid
            | Self::AsusRogHid
            | Self::Keyboard24gHid
            | Self::GamepadHid => 0,
            Self::StandardHid => 1,
            Self::SteelSeriesGg | Self::LogitechGHub => 2,
            Self::Bluetooth => 3,
            Self::XInput => 4,
        }
    }

    /// Readings whose source is coarse or stack-cached, where a single implausible large
    /// drop is more likely a glitch than a real discharge. Verified live GATT / vendor HID
    /// readings are never held back.
    pub fn is_uncertain(self) -> bool {
        matches!(self, Self::Bluetooth | Self::XInput)
    }

    /// Providers that only observe (never send feature reports) — used by `listen_only`.
    pub fn is_passive(self) -> bool {
        matches!(
            self,
            Self::Bluetooth
                | Self::BluetoothGatt
                | Self::XInput
                | Self::StandardHid
                | Self::GamepadHid
        )
    }
}
