// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::assigning_clones, clippy::format_collect)]
use crate::wireless_battery::vendors::*;

macro_rules! winrt_wait {
    ($op:expr, $cancel:expr, $timeout_ms:expr) => {{
        let op = $op;
        let deadline = Instant::now() + Duration::from_millis($timeout_ms);
        loop {
            // AsyncStatus: 0 = Started, 1 = Completed, 2 = Canceled, 3 = Error.
            if op.Status()?.0 != 0 {
                break;
            }
            if $cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
                let _ = op.Cancel();
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x8000_4004u32 as i32,
                )));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        op.GetResults()?
    }};
}

/// Calls WinRT `IClosable::Close()` on drop so early `?`, `cancel`, or timeout exits never
/// leak open OS Bluetooth or GATT sessions.
pub struct CloseGuard<T, F: FnOnce(&T)> {
    inner: T,
    close: Option<F>,
}

impl<T, F: FnOnce(&T)> CloseGuard<T, F> {
    fn new(inner: T, close: F) -> Self {
        Self {
            inner,
            close: Some(close),
        }
    }
}

impl<T, F: FnOnce(&T)> std::ops::Deref for CloseGuard<T, F> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<T, F: FnOnce(&T)> Drop for CloseGuard<T, F> {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            close(&self.inner);
        }
    }
}

/// Reads every Battery Service (0x180F) instance of each *connected* BLE device with an
/// uncached over-the-air read of Battery Level (0x2A19). Each device is isolated: a WinRT
/// error on one device (it vanished, access denied, timeout) skips only that device. Every
/// validated reading is published through `emit` as soon as its device completes, so one
/// stalled peripheral never discards the others.
///
/// Returns `None` only when WinRT / Bluetooth enumeration itself is unavailable (the caller
/// may then fall back to the stale registry cache), `Some(count)` otherwise.
pub fn ble_gatt_readings(cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) -> Option<usize> {
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCommunicationStatus, GattDeviceService,
    };
    use windows::Devices::Bluetooth::{
        BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
    };
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::GUID;

    const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
    const BATTERY_LEVEL: GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
        return None;
    }
    let initialized = hr.is_ok();

    let result = (|| -> windows::core::Result<usize> {
        let selector = BluetoothLEDevice::GetDeviceSelector()?;
        let devices = winrt_wait!(
            DeviceInformation::FindAllAsyncAqsFilter(&selector)?,
            cancel,
            800
        );
        let mut published = 0usize;
        for info in devices {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            // Every WinRT call below is per-device: an error ends this device only.
            let per_device = || -> windows::core::Result<Vec<WirelessReading>> {
                let device_id = info.Id()?;
                let mut name = info.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
                let device = CloseGuard::new(
                    winrt_wait!(BluetoothLEDevice::FromIdAsync(&device_id)?, cancel, 500),
                    |d: &BluetoothLEDevice| {
                        let _ = d.Close();
                    },
                );
                if device.ConnectionStatus()? != BluetoothConnectionStatus::Connected {
                    return Ok(Vec::new());
                }
                if name.trim().is_empty() {
                    name = device
                        .Name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default();
                }
                if name.trim().is_empty() {
                    name = "Bluetooth LE Device".to_owned();
                }
                let address = device.BluetoothAddress().unwrap_or(0);
                let services = winrt_wait!(
                    device.GetGattServicesForUuidWithCacheModeAsync(
                        BATTERY_SERVICE,
                        BluetoothCacheMode::Uncached
                    )?,
                    cancel,
                    700
                );
                if services.Status()? != GattCommunicationStatus::Success {
                    return Ok(Vec::new());
                }
                // Guard every returned GattDeviceService up front so an early `break` on
                // cancellation or any error still closes all open OS GATT sessions.
                let gatt_services: Vec<_> = services
                    .Services()?
                    .into_iter()
                    .map(|service| {
                        CloseGuard::new(service, |s: &GattDeviceService| {
                            let _ = s.Close();
                        })
                    })
                    .collect();
                // (attribute handle, level) for every Battery Service instance.
                let mut levels: Vec<(u16, u8)> = Vec::new();
                for service in gatt_services {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let handle = service.AttributeHandle().unwrap_or(u16::MAX);
                    let level = (|| -> windows::core::Result<Option<u8>> {
                        let characteristics = winrt_wait!(
                            service.GetCharacteristicsForUuidWithCacheModeAsync(
                                BATTERY_LEVEL,
                                BluetoothCacheMode::Uncached
                            )?,
                            cancel,
                            500
                        );
                        if characteristics.Status()? != GattCommunicationStatus::Success {
                            return Ok(None);
                        }
                        for characteristic in characteristics.Characteristics()? {
                            let read = (|| -> windows::core::Result<Option<u8>> {
                                let value = winrt_wait!(
                                    characteristic.ReadValueWithCacheModeAsync(
                                        BluetoothCacheMode::Uncached
                                    )?,
                                    cancel,
                                    500
                                );
                                if value.Status()? != GattCommunicationStatus::Success {
                                    return Ok(None);
                                }
                                let buffer = value.Value()?;
                                // Battery Level is exactly one uint8 in 0..=100.
                                if buffer.Length()? != 1 {
                                    return Ok(None);
                                }
                                let reader = DataReader::FromBuffer(&buffer)?;
                                let level = reader.ReadByte()?;
                                Ok((level <= 100).then_some(level))
                            })();
                            if let Ok(Some(level)) = read {
                                return Ok(Some(level));
                            }
                        }
                        Ok(None)
                    })();
                    if let Ok(Some(level)) = level {
                        levels.push((handle, level));
                    }
                }
                if levels.is_empty() || is_ignored_wired_device(&name) {
                    return Ok(Vec::new());
                }
                levels.sort_by_key(|(handle, _)| *handle);
                let base_id = if address != 0 {
                    bt_physical_id(address)
                } else {
                    format!(
                        "ble-gatt:{:08X}",
                        fnv1a_u32(device_id.to_string_lossy().as_bytes())
                    )
                };
                let dev_id_str = device_id.to_string_lossy();
                let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                    0,
                    0,
                    &name,
                    BatterySource::BluetoothGatt,
                    &dev_id_str,
                );
                let multi = levels.len() > 1;
                Ok(levels
                    .into_iter()
                    .enumerate()
                    .map(|(component, (_, level))| {
                        // Multi-battery peripherals (split earbuds, keyboard + dock) expose
                        // one Battery Service per component: one row each, primary first.
                        let (id, label) = if component == 0 {
                            (
                                base_id.clone(),
                                if multi {
                                    format!("{name} (1)")
                                } else {
                                    name.clone()
                                },
                            )
                        } else {
                            (
                                format!("{base_id}#{}", component + 1),
                                format!("{name} ({})", component + 1),
                            )
                        };
                        reading_with_meta(
                            id,
                            label,
                            percent_01(i32::from(level)),
                            true,
                            false,
                            BatterySource::BluetoothGatt,
                            kind,
                            None,
                        )
                    })
                    .collect())
            };
            if let Ok(items) = per_device() {
                for item in items {
                    published += 1;
                    emit(item);
                }
            }
        }
        Ok(published)
    })();
    if initialized {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    result.ok()
}

/// BLE GATT provider. Live readings are emitted progressively by [`ble_gatt_readings`];
/// the returned vector only ever holds the stale registry fallback used when WinRT itself
/// is unavailable.
pub fn probe_ble_gatt(cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) -> Vec<WirelessReading> {
    if ble_gatt_readings(cancel, emit).is_some() {
        return Vec::new();
    }
    let mut result = Vec::new();
    let roots = [
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Bluetooth\Devices",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Devices",
        ),
    ];
    for (root, path) in roots {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(key) = RegKey::open(root, path) else {
            continue;
        };
        for subkey in reg_subkeys(key.raw()) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Some(child) = RegKey::open(key.raw(), &subkey)
                && let Some(item) = ble_registry_reading(child.raw(), &subkey)
            {
                result.push(item);
            }
        }
    }
    result
}

// ---------------------------------------------------------------------------
// WS-4: Bluetooth PnP reader + G-Hub WebSocket / SteelSeries coreProps loopback
// ---------------------------------------------------------------------------

pub fn setupdi_prop_string(
    info_set: Handle,
    devinfo: &SpDevinfoData,
    key: &DevPropKey,
) -> Option<String> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 512];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info_set,
            devinfo,
            key,
            &mut prop_type,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut required,
            0,
        )
    } != 0;
    if !ok || prop_type != DEVPROP_TYPE_STRING {
        return None;
    }
    let len = (required as usize).min(buffer.len());
    let text = utf16_from_bytes(&buffer[..len]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

pub fn setupdi_prop_bool(
    info_set: Handle,
    devinfo: &SpDevinfoData,
    key: &DevPropKey,
) -> Option<bool> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 4];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info_set,
            devinfo,
            key,
            &mut prop_type,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut required,
            0,
        )
    } != 0;
    ok.then(|| parse_devprop_bool(prop_type, buffer.get(..required as usize)?))
        .flatten()
}

fn parse_devprop_bool(prop_type: u32, bytes: &[u8]) -> Option<bool> {
    // DEVPROP_BOOLEAN is one byte, with 0xFF for true and 0x00 for false.
    match (prop_type, bytes) {
        (DEVPROP_TYPE_BOOLEAN, [0xff]) => Some(true),
        (DEVPROP_TYPE_BOOLEAN, [0]) => Some(false),
        _ => None,
    }
}

pub fn setupdi_prop_is_present(info_set: Handle, devinfo: &SpDevinfoData) -> Option<bool> {
    setupdi_prop_bool(info_set, devinfo, &DEVPKEY_DEVICE_IS_PRESENT)
}

pub fn setupdi_prop_is_connected(info_set: Handle, devinfo: &SpDevinfoData) -> Option<bool> {
    setupdi_prop_bool(info_set, devinfo, &DEVPKEY_DEVICE_IS_CONNECTED)
}

/// `DEVPKEY_Device_ContainerId` as an upper-case `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`.
pub fn setupdi_prop_container(info_set: Handle, devinfo: &SpDevinfoData) -> Option<String> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 16];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info_set,
            devinfo,
            &DEVPKEY_DEVICE_CONTAINER_ID,
            &mut prop_type,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut required,
            0,
        )
    } != 0;
    if !ok || prop_type != DEVPROP_TYPE_GUID || required != 16 {
        return None;
    }
    let d1 = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    let d2 = u16::from_le_bytes([buffer[4], buffer[5]]);
    let d3 = u16::from_le_bytes([buffer[6], buffer[7]]);
    let tail: String = buffer[10..].iter().map(|b| format!("{b:02X}")).collect();
    let guid = format!(
        "{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{tail}",
        buffer[8], buffer[9]
    );
    (guid != "00000000-0000-0000-0000-000000000000").then_some(guid)
}

pub fn setupdi_prop_bluetooth_battery(info_set: Handle, devinfo: &SpDevinfoData) -> Option<i32> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 8];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            info_set,
            devinfo,
            &DEVPKEY_BLUETOOTH_BATTERY,
            &mut prop_type,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut required,
            0,
        )
    } != 0;
    ok.then(|| parse_bluetooth_battery_property(prop_type, buffer.get(..required as usize)?))
        .flatten()
}

fn parse_bluetooth_battery_property(prop_type: u32, bytes: &[u8]) -> Option<i32> {
    let value = match (prop_type, bytes) {
        (DEVPROP_TYPE_BYTE, [byte]) => u32::from(*byte),
        (DEVPROP_TYPE_UINT32, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
        _ => return None,
    };
    (value <= 100).then_some(value.cast_signed())
}

pub fn is_bluetooth_instance(instance: &str) -> bool {
    let upper = instance.to_ascii_uppercase();
    [
        "BTHENUM\\",
        "BTHLE\\",
        "BTHLEDEVICE\\",
        "BTHHFENUM\\",
        "BLUETOOTH\\",
        "BTHA2DP\\",
    ]
    .iter()
    .any(|prefix| upper.starts_with(prefix))
}

/// One present PnP node relevant to Bluetooth battery reporting.
pub struct BtPnpNode {
    pub(crate) instance: String,
    pub(crate) container: Option<String>,
    pub(crate) connected: Option<bool>,
    pub(crate) battery: Option<i32>,
    pub(crate) name: Option<String>,
}

/// Physical link state + identity of every physical Bluetooth device, derived from all its
/// PnP functions sharing one container.
#[derive(Default)]
pub struct BtTopology {
    pub(crate) nodes: Vec<BtPnpNode>,
    /// container -> any function reports `IsConnected == true` (Some(false) when only
    /// "disconnected" answers were seen, absent when nothing was reported).
    pub(crate) container_connected: HashMap<String, bool>,
    pub(crate) container_address: HashMap<String, u64>,
}

impl BtTopology {
    pub(crate) fn address_of(&self, node: &BtPnpNode) -> Option<u64> {
        bt_address_from_instance(&node.instance).or_else(|| {
            node.container
                .as_ref()
                .and_then(|c| self.container_address.get(c).copied())
        })
    }

    /// Verified physical link state: the node's own `IsConnected`, else its container's.
    pub(crate) fn connected(&self, node: &BtPnpNode) -> Option<bool> {
        match node.connected {
            Some(true) => Some(true),
            own => node
                .container
                .as_ref()
                .and_then(|c| self.container_connected.get(c).copied())
                .map(|c| c || own == Some(true))
                .or(own),
        }
    }

    pub(crate) fn physical_id(&self, node: &BtPnpNode) -> String {
        if let Some(address) = self.address_of(node) {
            return bt_physical_id(address);
        }
        if let Some(container) = &node.container {
            return format!("bt-c:{container}");
        }
        format!(
            "bt-pnp:{:08X}",
            fnv1a_u32(node.instance.to_ascii_uppercase().as_bytes())
        )
    }
}

/// A battery property on a connected, healthy device in the Bluetooth setup class.
pub struct PnpBluetoothBattery {
    pub instance: String,
    pub name: String,
    pub percent: u32,
}

/// Enumerates live Bluetooth battery properties for the widget's PnP fallback. Keeping the
/// device instance ID lets the caller preserve the existing MAC and legacy ID matching.
pub fn query_pnp_bluetooth_batteries() -> std::io::Result<Vec<PnpBluetoothBattery>> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_Status, CR_SUCCESS, DN_HAS_PROBLEM,
    };
    use windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS;

    const BLUETOOTH_CLASS: Guid = Guid {
        data1: 0xE0CB_F06C,
        data2: 0xCD8B,
        data3: 0x4647,
        data4: [0xBB, 0x8A, 0x26, 0x3B, 0x43, 0xF0, 0xF9, 0x74],
    };

    struct DeviceSet(Handle);
    impl Drop for DeviceSet {
        fn drop(&mut self) {
            // SAFETY: this is the valid set returned by SetupDiGetClassDevsW.
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    // SAFETY: valid class GUID and no enumerator or parent window.
    let set = unsafe { SetupDiGetClassDevsW(&BLUETOOTH_CLASS, std::ptr::null(), 0, DIGCF_PRESENT) };
    if invalid(set) {
        return Err(std::io::Error::last_os_error());
    }
    let set = DeviceSet(set);
    let mut batteries = Vec::new();
    for index in 0.. {
        let mut devinfo = SpDevinfoData {
            cb_size: size_of::<SpDevinfoData>() as u32,
            // SAFETY: the remaining fields are integers and an integer-only GUID.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: the set is live and devinfo is sized for SetupAPI.
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &raw mut devinfo) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS.cast_signed()) {
                break;
            }
            return Err(error);
        }
        let mut status = 0;
        let mut problem = 0;
        // SAFETY: dev_inst came from the enumerated node, with two valid output pointers.
        if unsafe { CM_Get_DevNode_Status(&raw mut status, &raw mut problem, devinfo.dev_inst, 0) }
            != CR_SUCCESS
            || status & DN_HAS_PROBLEM != 0
        {
            continue;
        }
        let Some(percent) = setupdi_prop_bluetooth_battery(set.0, &devinfo) else {
            continue;
        };
        if setupdi_prop_is_connected(set.0, &devinfo) != Some(true) {
            continue;
        }
        let Some(instance) = setupdi_prop_string(set.0, &devinfo, &DEVPKEY_DEVICE_INSTANCE_ID)
        else {
            continue;
        };
        let Some(name) = setupdi_prop_string(set.0, &devinfo, &DEVPKEY_DEVICE_FRIENDLY_NAME)
            .or_else(|| setupdi_prop_string(set.0, &devinfo, &DEVPKEY_NAME))
        else {
            continue;
        };
        batteries.push(PnpBluetoothBattery {
            instance,
            name,
            percent: percent.cast_unsigned(),
        });
    }
    Ok(batteries)
}

pub fn collect_bluetooth_topology(cancel: &AtomicBool) -> Option<BtTopology> {
    let set = unsafe {
        SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            0,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if invalid(set) {
        return None;
    }
    let mut topology = BtTopology::default();
    for index in 0..2048u32 {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut devinfo: SpDevinfoData = unsafe { std::mem::zeroed() };
        devinfo.cb_size = size_of::<SpDevinfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set, index, &mut devinfo) } == 0 {
            break;
        }
        if setupdi_prop_is_present(set, &devinfo) == Some(false) {
            continue;
        }
        let battery = setupdi_prop_bluetooth_battery(set, &devinfo);
        let Some(instance) = setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_INSTANCE_ID) else {
            continue;
        };
        if battery.is_none() && !is_bluetooth_instance(&instance) {
            continue;
        }
        let container = setupdi_prop_container(set, &devinfo)
            .filter(|c| !c.eq_ignore_ascii_case(LOCAL_MACHINE_CONTAINER));
        let connected = setupdi_prop_is_connected(set, &devinfo);
        let name = battery.and_then(|_| {
            setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_FRIENDLY_NAME)
                .or_else(|| setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_DESC))
        });
        if let Some(container) = &container {
            if let Some(state) = connected {
                let entry = topology
                    .container_connected
                    .entry(container.clone())
                    .or_insert(false);
                *entry |= state;
            }
            if let Some(address) = bt_address_from_instance(&instance) {
                topology
                    .container_address
                    .entry(container.clone())
                    .or_insert(address);
            }
        }
        topology.nodes.push(BtPnpNode {
            instance,
            container,
            connected,
            battery,
            name,
        });
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    Some(topology)
}

/// WinRT cross-check of the physical link when PnP did not report `IsConnected`.
pub fn winrt_bluetooth_connected(address: u64, cancel: &AtomicBool) -> Option<bool> {
    use windows::Devices::Bluetooth::{
        BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
        return None;
    }
    let classic = (|| -> windows::core::Result<bool> {
        let device = CloseGuard::new(
            winrt_wait!(
                BluetoothDevice::FromBluetoothAddressAsync(address)?,
                cancel,
                400
            ),
            |d: &BluetoothDevice| {
                let _ = d.Close();
            },
        );
        Ok(device.ConnectionStatus()? == BluetoothConnectionStatus::Connected)
    })();
    let state = match classic {
        Ok(true) => Some(true),
        _ => (|| -> windows::core::Result<bool> {
            let device = CloseGuard::new(
                winrt_wait!(
                    BluetoothLEDevice::FromBluetoothAddressAsync(address)?,
                    cancel,
                    400
                ),
                |d: &BluetoothLEDevice| {
                    let _ = d.Close();
                },
            );
            Ok(device.ConnectionStatus()? == BluetoothConnectionStatus::Connected)
        })()
        .ok()
        .or(classic.ok()),
    };
    if hr.is_ok() {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    state
}

/// Reads Bluetooth battery percentages from Windows PnP (`DEVPKEY_Bluetooth_Battery`) —
/// AirPods/Beats, Sony WH/WF, Bose, Jabra, Galaxy Buds, HFP/BLE peripherals — with zero
/// PowerShell spawns. `DEVPKEY_Device_IsPresent` only means "paired and enumerated": a
/// switched-off headset keeps its last battery value there. A reading is therefore live
/// only when the physical link is verified (`DEVPKEY_Device_IsConnected` on the node or any
/// function in its `ContainerId`, else WinRT `ConnectionStatus`); unverified values are
/// never presented as live. Rows are keyed by Bluetooth address / container, never by name.
pub fn bluetooth_pnp_readings(cancel: &AtomicBool) -> Vec<WirelessReading> {
    let mut seen = HashSet::new();
    let mut readings = Vec::new();
    let Some(topology) = collect_bluetooth_topology(cancel) else {
        return readings;
    };
    let mut winrt_checked: HashMap<u64, Option<bool>> = HashMap::new();
    for node in &topology.nodes {
        if cancel.load(Ordering::Relaxed) || readings.len() >= 32 {
            break;
        }
        let Some(level) = node.battery else {
            continue;
        };
        let connected = topology.connected(node).or_else(|| {
            let address = topology.address_of(node)?;
            *winrt_checked
                .entry(address)
                .or_insert_with(|| winrt_bluetooth_connected(address, cancel))
        });
        if connected != Some(true) {
            continue;
        }
        let raw_name = node
            .name
            .clone()
            .unwrap_or_else(|| normalize_name(&node.instance));
        let name = crate::wireless_vendors_ext::clean_bluetooth_device_name(&raw_name);
        if is_ignored_wired_device(&name) {
            continue;
        }
        let id = topology.physical_id(node);
        if !seen.insert(id.clone()) {
            continue;
        }
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
            0,
            0,
            &name,
            BatterySource::Bluetooth,
            &node.instance,
        );
        readings.push(reading_with_meta(
            id,
            name,
            percent_01(level),
            true,
            false,
            BatterySource::Bluetooth,
            kind,
            None,
        ));
    }

    // Secondary fallback: the PnP registry copy, only for present Bluetooth instances. It is
    // a last-known snapshot with unknown sample time, so it is always marked stale.
    const BATTERY_LEVEL_PROPERTY: &str = "{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2";
    const BATTERY_LIFE_PROPERTY: &str = "System.Devices.BatteryLife";
    const NAME_KEYS: &[&str] = &["FriendlyName", "Name", "DisplayName"];
    const LEVEL_KEYS: &[&str] = &[
        BATTERY_LEVEL_PROPERTY,
        BATTERY_LIFE_PROPERTY,
        "BatteryLevel",
        "BatteryPercent",
    ];
    const ROOTS: &[(Handle, &str, &str)] = &[
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Enum\Bluetooth",
            "BLUETOOTH",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Enum\BTHENUM",
            "BTHENUM",
        ),
    ];
    let present: HashMap<String, &BtPnpNode> = topology
        .nodes
        .iter()
        .map(|node| (node.instance.to_ascii_uppercase(), node))
        .collect();
    if present.is_empty() {
        return readings;
    }
    for &(root, path, prefix) in ROOTS {
        if cancel.load(Ordering::Relaxed) || readings.len() >= 32 {
            break;
        }
        let Some(key) = RegKey::open(root, path) else {
            continue;
        };
        for family in reg_subkeys(key.raw()).into_iter().take(64) {
            if cancel.load(Ordering::Relaxed) || readings.len() >= 32 {
                break;
            }
            let Some(family_key) = RegKey::open(key.raw(), &family) else {
                continue;
            };
            for instance in reg_subkeys(family_key.raw()).into_iter().take(64) {
                if cancel.load(Ordering::Relaxed) || readings.len() >= 32 {
                    break;
                }
                let full_instance = format!("{prefix}\\{family}\\{instance}").to_ascii_uppercase();
                let Some(node) = present.get(&full_instance) else {
                    continue;
                };
                // Paired-but-off devices explicitly reporting `IsConnected == false` must not
                // be emitted from the registry fallback as `(cached)` on fresh launch.
                if topology.connected(node) == Some(false)
                    || topology
                        .address_of(node)
                        .and_then(|addr| winrt_checked.get(&addr).copied().flatten())
                        == Some(false)
                {
                    continue;
                }
                let id = topology.physical_id(node);
                if seen.contains(&id) {
                    continue;
                }
                let Some(reg_node) = RegKey::open(family_key.raw(), &instance) else {
                    continue;
                };
                let level = LEVEL_KEYS
                    .iter()
                    .find_map(|name| reg_percent(reg_node.raw(), name))
                    .or_else(|| {
                        RegKey::open(reg_node.raw(), "Device Parameters").and_then(|params| {
                            LEVEL_KEYS
                                .iter()
                                .find_map(|name| reg_percent(params.raw(), name))
                        })
                    });
                let Some(level) = level else {
                    continue;
                };
                let raw_name = NAME_KEYS
                    .iter()
                    .find_map(|name| reg_string(reg_node.raw(), name))
                    .unwrap_or_else(|| normalize_name(&instance));
                let name = crate::wireless_vendors_ext::clean_bluetooth_device_name(&raw_name);
                if is_ignored_wired_device(&name) {
                    continue;
                }
                let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                    0,
                    0,
                    &name,
                    BatterySource::Bluetooth,
                    &full_instance,
                );
                seen.insert(id.clone());
                let mut item = reading_with_meta(
                    id,
                    name,
                    percent_01(level),
                    false,
                    false,
                    BatterySource::Bluetooth,
                    kind,
                    None,
                );
                item.stale = true;
                readings.push(item);
            }
        }
    }
    readings
}

#[cfg(test)]
mod topology_tests {
    use super::*;

    fn node(instance: &str, container: Option<&str>, connected: Option<bool>) -> BtPnpNode {
        BtPnpNode {
            instance: instance.to_owned(),
            container: container.map(str::to_owned),
            connected,
            battery: None,
            name: None,
        }
    }

    /// Dual-mode devices expose the `DEVPKEY_Bluetooth_Battery` on a PnP function whose own
    /// `IsConnected` reports false while a sibling function in the same `ContainerId` holds
    /// the live link. The battery node must inherit the sibling's connection.
    #[test]
    fn container_sibling_connection_keeps_dual_mode_battery_alive() {
        let mut topology = BtTopology::default();
        let battery_node = node(
            r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0",
            Some("11111111-2222-3333-4444-555555555555"),
            Some(false),
        );
        let sibling = node(
            r"BTHENUM\{0000110B}_...\7&1&0&AABBCCDDEEFF_C",
            Some("11111111-2222-3333-4444-555555555555"),
            Some(true),
        );
        topology
            .container_connected
            .insert("11111111-2222-3333-4444-555555555555".to_owned(), true);
        topology.container_address.insert(
            "11111111-2222-3333-4444-555555555555".to_owned(),
            0xAABB_CCDDEEFF,
        );
        assert_eq!(topology.connected(&battery_node), Some(true));
        assert_eq!(topology.address_of(&battery_node), Some(0xAABB_CCDDEEFF));
        assert_eq!(
            topology.physical_id(&battery_node),
            bt_physical_id(0xAABB_CCDDEEFF)
        );
        assert_eq!(topology.connected(&sibling), Some(true));

        // All functions of the container report disconnected: no reading may be produced.
        let mut offline = BtTopology::default();
        let offline_node = node(
            r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0",
            Some("11111111-2222-3333-4444-555555555555"),
            Some(false),
        );
        offline
            .container_connected
            .insert("11111111-2222-3333-4444-555555555555".to_owned(), false);
        assert_eq!(offline.connected(&offline_node), Some(false));
    }
}

#[cfg(test)]
mod pnp_property_tests {
    use super::*;

    #[test]
    fn native_battery_property_preserves_zero_and_rejects_invalid_levels() {
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_BYTE, &[0]),
            Some(0)
        );
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_UINT32, &[100, 0, 0, 0]),
            Some(100)
        );
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_BYTE, &[101]),
            None
        );
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_UINT32, &[0, 1, 0, 0]),
            None
        );
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_UINT32, &[80]),
            None
        );
        assert_eq!(
            parse_bluetooth_battery_property(DEVPROP_TYPE_BOOLEAN, &[0]),
            None
        );
    }

    #[test]
    fn native_connection_property_requires_a_valid_devprop_boolean() {
        assert_eq!(
            parse_devprop_bool(DEVPROP_TYPE_BOOLEAN, &[0xff]),
            Some(true)
        );
        assert_eq!(parse_devprop_bool(DEVPROP_TYPE_BOOLEAN, &[0]), Some(false));
        assert_eq!(parse_devprop_bool(DEVPROP_TYPE_BOOLEAN, &[1]), None);
        assert_eq!(parse_devprop_bool(DEVPROP_TYPE_BOOLEAN, &[]), None);
        assert_eq!(parse_devprop_bool(DEVPROP_TYPE_BOOLEAN, &[0xff, 0]), None);
        assert_eq!(parse_devprop_bool(DEVPROP_TYPE_BYTE, &[0xff]), None);
    }
}
