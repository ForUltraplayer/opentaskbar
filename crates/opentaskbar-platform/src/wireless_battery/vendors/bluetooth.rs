#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::format_collect,
    clippy::significant_drop_tightening
)]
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

/// Calls `IClosable::Close()` on drop so early `?`, `cancel`, or timeout exits never
/// leak open Bluetooth or GATT sessions.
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

    fn into_inner(mut self) -> T {
        self.close = None;
        // Move `inner` out without invoking `close`; `Drop` sees `close == None`.
        unsafe {
            let value = std::ptr::read(&self.inner);
            std::mem::forget(self);
            value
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

// ---------------------------------------------------------------------------
// Pure BLE GATT battery parsing, merging, and HID container metadata
// ---------------------------------------------------------------------------

/// Standard GATT Battery Level (`0x2A19`) payload: one unsigned byte in `0..=100`.
pub fn parse_gatt_battery_level(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [level] if *level <= 100 => Some(*level),
        _ => None,
    }
}

/// One battery level sample read or notified from a BLE Battery Service (`0x180F`)
/// characteristic (`0x2A19`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BleBatterySample {
    pub service_handle: u16,
    pub char_handle: u16,
    pub level: u8,
    pub label_hint: Option<String>,
}

/// Deduplicates and sorts BLE battery samples deterministically by
/// `(service_handle, char_handle)` so multi-battery devices keep stable row identities.
pub fn merge_ble_battery_samples(mut samples: Vec<BleBatterySample>) -> Vec<BleBatterySample> {
    samples.retain(|sample| sample.level <= 100);
    samples.sort_by_key(|sample| (sample.service_handle, sample.char_handle));
    let mut deduped: Vec<BleBatterySample> = Vec::with_capacity(samples.len());
    for sample in samples {
        if let Some(last) = deduped.last_mut()
            && last.service_handle == sample.service_handle
            && last.char_handle == sample.char_handle
        {
            if last.label_hint.is_none() {
                last.label_hint = sample.label_hint;
            }
            last.level = sample.level;
        } else {
            deduped.push(sample);
        }
    }
    deduped
}

/// Turns one connected BLE peripheral's battery characteristic samples into one or more
/// [`WirelessReading`] rows (`base_id` for primary, `base_id#2`, `base_id#3`, ... for
/// secondary components such as split earbuds or a mouse + charging dock).
pub fn build_ble_gatt_readings(
    base_id: &str,
    device_name: &str,
    kind: WirelessDeviceKind,
    samples: Vec<BleBatterySample>,
) -> Vec<WirelessReading> {
    let merged = merge_ble_battery_samples(samples);
    if merged.is_empty() || is_ignored_wired_device(device_name) {
        return Vec::new();
    }
    let multi = merged.len() > 1;
    merged
        .into_iter()
        .enumerate()
        .map(|(component, sample)| {
            let suffix = sample
                .label_hint
                .as_deref()
                .map(str::trim)
                .filter(|hint| !hint.is_empty() && hint.len() <= 24);
            let (id, label) = if component == 0 {
                (
                    base_id.to_owned(),
                    if multi {
                        match suffix {
                            Some(hint) => format!("{device_name} ({hint})"),
                            None => format!("{device_name} (1)"),
                        }
                    } else {
                        device_name.to_owned()
                    },
                )
            } else {
                let label = match suffix {
                    Some(hint) => format!("{device_name} ({hint})"),
                    None => format!("{device_name} ({})", component + 1),
                };
                (format!("{base_id}#{}", component + 1), label)
            };
            reading_with_meta(
                id,
                label,
                percent_01(i32::from(sample.level)),
                true,
                false,
                BatterySource::BluetoothGatt,
                kind,
                None,
            )
        })
        .collect()
}

/// Hardware classification hints derived from all HID collections sharing a physical
/// device container.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HidContainerMeta {
    pub usage: Option<(u16, u16)>,
    pub vid: u16,
    pub pid: u16,
    pub kind: Option<WirelessDeviceKind>,
}

/// Indexes enumerated HID devices by uppercase `ContainerId` so Bluetooth providers can
/// classify HID-over-GATT / classic HID peripherals from their sibling HID usages.
pub fn hid_container_metadata(devices: &[HidDevice]) -> HashMap<String, HidContainerMeta> {
    let mut map: HashMap<String, HidContainerMeta> = HashMap::new();
    for device in devices {
        let key = device.container.trim().to_ascii_uppercase();
        if key.is_empty() || key == LOCAL_MACHINE_CONTAINER {
            continue;
        }
        let entry = map.entry(key).or_default();
        if entry.vid == 0 && device.vid != 0 {
            entry.vid = device.vid;
        }
        if entry.pid == 0 && device.pid != 0 {
            entry.pid = device.pid;
        }
        if let Some(kind) =
            crate::wireless_vendors_ext::classify_hid_usage(device.usage_page, device.usage)
            && entry.kind.is_none()
        {
            entry.usage = Some((device.usage_page, device.usage));
            entry.kind = Some(kind);
        }
    }
    map
}

// ---------------------------------------------------------------------------
// BLE GATT notification cache & event-driven connect/disconnect watcher
// ---------------------------------------------------------------------------

const MAX_BLE_NOTIFY_DEVICES: usize = 16;

static BLE_EVENT_DIRTY: AtomicBool = AtomicBool::new(false);

/// Returns `true` once after a Bluetooth device arrival/removal, link-state transition,
/// or GATT battery notification so the widget worker can re-probe without waiting for the
/// periodic poll interval.
pub fn take_bluetooth_change_pending() -> bool {
    BLE_EVENT_DIRTY.swap(false, Ordering::AcqRel)
}

#[cfg(test)]
pub(crate) fn mark_bluetooth_change_pending_for_test() {
    BLE_EVENT_DIRTY.store(true, Ordering::Release);
}

struct BleDeviceSubscriptions {
    device: windows::Devices::Bluetooth::BluetoothLEDevice,
    conn_token: Option<i64>,
    disconnected: Arc<AtomicBool>,
    services: Vec<windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService>,
    chars: Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        i64,
    )>,
}

impl Drop for BleDeviceSubscriptions {
    fn drop(&mut self) {
        for (characteristic, token) in self.chars.drain(..) {
            let _ = characteristic.RemoveValueChanged(token);
        }
        for service in self.services.drain(..) {
            let _ = service.Close();
        }
        if let Some(token) = self.conn_token.take() {
            let _ = self.device.RemoveConnectionStatusChanged(token);
        }
        let _ = self.device.Close();
    }
}

#[derive(Default)]
struct BleNotifyRegistry {
    values: HashMap<(String, u16), (u8, Instant)>,
    subscriptions: HashMap<String, BleDeviceSubscriptions>,
}

static BLE_NOTIFY_REGISTRY: OnceLock<Mutex<BleNotifyRegistry>> = OnceLock::new();
static BLE_NOTIFY_SIGNAL: OnceLock<(Mutex<u64>, std::sync::Condvar)> = OnceLock::new();

fn ble_notify_registry() -> &'static Mutex<BleNotifyRegistry> {
    BLE_NOTIFY_REGISTRY.get_or_init(|| Mutex::new(BleNotifyRegistry::default()))
}

fn ble_notify_signal() -> &'static (Mutex<u64>, std::sync::Condvar) {
    BLE_NOTIFY_SIGNAL.get_or_init(|| (Mutex::new(0), std::sync::Condvar::new()))
}

fn record_ble_notified_level(device_key: &str, char_handle: u16, level: u8) {
    if level > 100 {
        return;
    }
    if let Ok(mut reg) = ble_notify_registry().lock() {
        if reg.values.len() >= 128
            && !reg
                .values
                .contains_key(&(device_key.to_owned(), char_handle))
        {
            let now = Instant::now();
            reg.values
                .retain(|_, (_, ts)| now.saturating_duration_since(*ts) <= STALE_WINDOW);
        }
        reg.values.insert(
            (device_key.to_owned(), char_handle),
            (level, Instant::now()),
        );
    }
    BLE_EVENT_DIRTY.store(true, Ordering::Release);
    let (lock, cvar) = ble_notify_signal();
    if let Ok(mut seq) = lock.lock() {
        *seq = seq.wrapping_add(1);
        cvar.notify_all();
    }
}

fn lookup_ble_notified_level(device_key: &str, char_handle: u16) -> Option<u8> {
    let reg = ble_notify_registry().lock().ok()?;
    let &(level, ts) = reg.values.get(&(device_key.to_owned(), char_handle))?;
    (ts.elapsed() <= STALE_WINDOW).then_some(level)
}

fn prune_ble_notify_registry(connected_keys: &HashSet<String>) {
    let Ok(mut reg) = ble_notify_registry().lock() else {
        return;
    };
    let mut dropped = Vec::new();
    reg.subscriptions.retain(|key, sub| {
        let keep = !sub.disconnected.load(Ordering::Acquire) && connected_keys.contains(key);
        if !keep {
            dropped.push(key.clone());
        }
        keep
    });
    for key in &dropped {
        reg.values.retain(|(dev_key, _), _| dev_key != key);
    }
    let now = Instant::now();
    reg.values.retain(|(dev_key, _), (_, ts)| {
        connected_keys.contains(dev_key) && now.saturating_duration_since(*ts) <= STALE_WINDOW
    });
}

fn wait_for_ble_notify_level(
    device_key: &str,
    char_handle: u16,
    initial_seq: u64,
    timeout_ms: u64,
    cancel: &AtomicBool,
) -> Option<u8> {
    if let Some(level) = lookup_ble_notified_level(device_key, char_handle) {
        return Some(level);
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let (lock, cvar) = ble_notify_signal();
    let mut seq = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while *seq == initial_seq {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let step = remaining.min(Duration::from_millis(40));
        seq = match cvar.wait_timeout(seq, step) {
            Ok((guard, _)) => guard,
            Err(poisoned) => poisoned.into_inner().0,
        };
        if let Some(level) = lookup_ble_notified_level(device_key, char_handle) {
            return Some(level);
        }
    }
    drop(seq);
    lookup_ble_notified_level(device_key, char_handle)
}

struct BtDeviceWatcherState {
    watcher: windows::Devices::Enumeration::DeviceWatcher,
    added_token: i64,
    removed_token: i64,
    updated_token: i64,
    enum_done_token: i64,
}

impl Drop for BtDeviceWatcherState {
    fn drop(&mut self) {
        let _ = self.watcher.RemoveAdded(self.added_token);
        let _ = self.watcher.RemoveRemoved(self.removed_token);
        let _ = self.watcher.RemoveUpdated(self.updated_token);
        let _ = self
            .watcher
            .RemoveEnumerationCompleted(self.enum_done_token);
        let _ = self.watcher.Stop();
    }
}

static BT_DEVICE_WATCHER: OnceLock<Mutex<Option<BtDeviceWatcherState>>> = OnceLock::new();

fn bt_device_watcher() -> &'static Mutex<Option<BtDeviceWatcherState>> {
    BT_DEVICE_WATCHER.get_or_init(|| Mutex::new(None))
}

/// Starts a lightweight event-driven AEP watcher for Bluetooth Classic and BLE connect,
/// disconnect, and battery-property changes. Runs strictly on the platform thread pool
/// with zero polling loops.
fn ensure_bluetooth_watcher_started() {
    use windows::Devices::Enumeration::{
        DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::core::{HSTRING, IInspectable};
    use windows_collections::IIterable;

    let Ok(mut slot) = bt_device_watcher().lock() else {
        return;
    };
    if slot.is_some() {
        return;
    }
    let filter = HSTRING::from(
        "System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" \
         OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\"",
    );
    let props: IIterable<HSTRING> = vec![
        HSTRING::from("System.Devices.Aep.IsConnected"),
        HSTRING::from("{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2"),
        HSTRING::from("System.Devices.BatteryLife"),
        HSTRING::from("System.Devices.BatteryPlusCharging"),
    ]
    .into();
    let Ok(watcher) = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &filter,
        &props,
        DeviceInformationKind::AssociationEndpoint,
    ) else {
        return;
    };

    let enumerated = Arc::new(AtomicBool::new(false));
    let enum_added = Arc::clone(&enumerated);
    let Ok(added_token) = watcher.Added(
        &TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, _| {
            if enum_added.load(Ordering::Acquire) {
                BLE_EVENT_DIRTY.store(true, Ordering::Release);
            }
            Ok(())
        }),
    ) else {
        return;
    };
    let enum_removed = Arc::clone(&enumerated);
    let Ok(removed_token) = watcher.Removed(&TypedEventHandler::<
        DeviceWatcher,
        DeviceInformationUpdate,
    >::new(move |_, _| {
        if enum_removed.load(Ordering::Acquire) {
            BLE_EVENT_DIRTY.store(true, Ordering::Release);
        }
        Ok(())
    })) else {
        let _ = watcher.RemoveAdded(added_token);
        return;
    };
    let enum_updated = Arc::clone(&enumerated);
    let Ok(updated_token) = watcher.Updated(&TypedEventHandler::<
        DeviceWatcher,
        DeviceInformationUpdate,
    >::new(move |_, args| {
        if enum_updated.load(Ordering::Acquire)
            && let Some(update) = args.as_ref()
            && let Ok(changed) = update.Properties()
        {
            let relevant = [
                "System.Devices.Aep.IsConnected",
                "{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2",
                "System.Devices.BatteryLife",
                "System.Devices.BatteryPlusCharging",
            ]
            .iter()
            .any(|key| changed.HasKey(&HSTRING::from(*key)).unwrap_or(false));
            if relevant {
                BLE_EVENT_DIRTY.store(true, Ordering::Release);
            }
        }
        Ok(())
    })) else {
        let _ = watcher.RemoveAdded(added_token);
        let _ = watcher.RemoveRemoved(removed_token);
        return;
    };
    let enum_done = Arc::clone(&enumerated);
    let Ok(enum_done_token) = watcher.EnumerationCompleted(&TypedEventHandler::<
        DeviceWatcher,
        IInspectable,
    >::new(move |_, _| {
        enum_done.store(true, Ordering::Release);
        Ok(())
    })) else {
        let _ = watcher.RemoveAdded(added_token);
        let _ = watcher.RemoveRemoved(removed_token);
        let _ = watcher.RemoveUpdated(updated_token);
        return;
    };

    if watcher.Start().is_ok() {
        *slot = Some(BtDeviceWatcherState {
            watcher,
            added_token,
            removed_token,
            updated_token,
            enum_done_token,
        });
    } else {
        let _ = watcher.RemoveAdded(added_token);
        let _ = watcher.RemoveRemoved(removed_token);
        let _ = watcher.RemoveUpdated(updated_token);
        let _ = watcher.RemoveEnumerationCompleted(enum_done_token);
    }
}

/// Stops the Bluetooth connect/disconnect watcher and closes all open BLE GATT
/// notification subscriptions and cached notification samples.
pub fn clear_ble_notify_state() {
    BLE_EVENT_DIRTY.store(false, Ordering::Release);
    if let Ok(mut slot) = bt_device_watcher().lock() {
        *slot = None;
    }
    if let Ok(mut reg) = ble_notify_registry().lock() {
        reg.subscriptions.clear();
        reg.values.clear();
    }
}

// ---------------------------------------------------------------------------
// BLE GATT Battery Service (0x180F / 0x2A19) live reader
// ---------------------------------------------------------------------------

fn read_gatt_characteristic_level(
    characteristic: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
    cache_mode: windows::Devices::Bluetooth::BluetoothCacheMode,
    cancel: &AtomicBool,
    timeout_ms: u64,
) -> Option<u8> {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Storage::Streams::DataReader;

    let result = (|| -> windows::core::Result<Option<u8>> {
        let value = winrt_wait!(
            characteristic.ReadValueWithCacheModeAsync(cache_mode)?,
            cancel,
            timeout_ms
        );
        if value.Status()? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let buffer = value.Value()?;
        let len = buffer.Length()? as usize;
        if len == 0 || len > 8 {
            return Ok(None);
        }
        let reader = DataReader::FromBuffer(&buffer)?;
        let mut bytes = vec![0u8; len];
        reader.ReadBytes(&mut bytes)?;
        Ok(parse_gatt_battery_level(&bytes))
    })();
    result.ok().flatten()
}

/// Reads every Battery Service (0x180F) instance and every Battery Level (0x2A19)
/// characteristic of each connected BLE device. Tries uncached over-the-air reads first,
/// falls back to cached reads for HID-over-GATT peripherals that reject uncached reads,
/// and subscribes to standard GATT notifications for notify-only or cache-only devices.
///
/// Returns `None` only when runtime / Bluetooth enumeration itself is unavailable (the
/// caller may then fall back to the stale registry cache), `Some(count)` otherwise.
pub fn ble_gatt_readings(cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) -> Option<usize> {
    ble_gatt_readings_with_hid(cancel, &[], emit)
}

/// Same as [`ble_gatt_readings`] with pre-enumerated HID container metadata for accurate
/// device-kind classification of BLE HID-over-GATT peripherals.
pub fn ble_gatt_readings_with_hid(
    cancel: &AtomicBool,
    hid_devices: &[HidDevice],
    emit: &dyn Fn(WirelessReading),
) -> Option<usize> {
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattCharacteristicProperties,
        GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
        GattDeviceService, GattValueChangedEventArgs,
    };
    use windows::Devices::Bluetooth::{
        BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
    };
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::{GUID, HSTRING, IInspectable, Interface};
    use windows_collections::IIterable;

    const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
    const BATTERY_LEVEL: GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
        return None;
    }
    let initialized = hr.is_ok();
    ensure_bluetooth_watcher_started();

    let hid_meta = hid_container_metadata(hid_devices);

    let result = (|| -> windows::core::Result<usize> {
        let selector = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
            BluetoothConnectionStatus::Connected,
        )
        .or_else(|_| BluetoothLEDevice::GetDeviceSelector())?;
        let extra_props: IIterable<HSTRING> = vec![
            HSTRING::from("System.Devices.Aep.ContainerId"),
            HSTRING::from("System.Devices.Aep.Bluetooth.Le.Appearance"),
        ]
        .into();
        let devices = if let Ok(op) =
            DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector, &extra_props)
        {
            winrt_wait!(op, cancel, 500)
        } else {
            winrt_wait!(
                DeviceInformation::FindAllAsyncAqsFilter(&selector)?,
                cancel,
                500
            )
        };

        // Drop any subscriptions whose device already signalled disconnect so a
        // reconnected peripheral can subscribe cleanly on this pass.
        if let Ok(mut reg) = ble_notify_registry().lock() {
            reg.subscriptions
                .retain(|_, sub| !sub.disconnected.load(Ordering::Acquire));
        }

        let mut connected_keys = HashSet::new();
        let mut published = 0usize;
        for info in devices {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            // Every call below is per-device: an error ends this device only.
            let mut per_device = || -> windows::core::Result<Vec<WirelessReading>> {
                let device_id = info.Id()?;
                let dev_id_str = device_id.to_string_lossy();
                let mut name = info.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
                let info_props = info.Properties().ok();
                let info_container = info_props
                    .as_ref()
                    .and_then(|p| prop_guid_upper(p, "System.Devices.Aep.ContainerId"))
                    .filter(|c| !c.eq_ignore_ascii_case(LOCAL_MACHINE_CONTAINER));
                let mut ble_appearance = info_props
                    .as_ref()
                    .and_then(|p| prop_u16(p, "System.Devices.Aep.Bluetooth.Le.Appearance"))
                    .filter(|&v| v != 0);

                let device = CloseGuard::new(
                    winrt_wait!(BluetoothLEDevice::FromIdAsync(&device_id)?, cancel, 350),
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
                if ble_appearance.is_none() {
                    ble_appearance = device
                        .Appearance()
                        .ok()
                        .and_then(|a| a.RawValue().ok())
                        .filter(|&v| v != 0);
                }
                let address = device.BluetoothAddress().unwrap_or(0);
                let base_id = if address != 0 {
                    bt_physical_id(address)
                } else {
                    format!("ble-gatt:{:08X}", fnv1a_u32(dev_id_str.as_bytes()))
                };
                connected_keys.insert(base_id.clone());

                // Try cached service table first (instant on HID-over-GATT devices already
                // enumerated by the host driver), then fall back to uncached discovery.
                let services_res = (|| -> windows::core::Result<Vec<GattDeviceService>> {
                    let cached = winrt_wait!(
                        device.GetGattServicesForUuidWithCacheModeAsync(
                            BATTERY_SERVICE,
                            BluetoothCacheMode::Cached
                        )?,
                        cancel,
                        250
                    );
                    if cached.Status()? == GattCommunicationStatus::Success {
                        let list: Vec<_> = cached.Services()?.into_iter().collect();
                        if !list.is_empty() {
                            return Ok(list);
                        }
                    }
                    let uncached = winrt_wait!(
                        device.GetGattServicesForUuidWithCacheModeAsync(
                            BATTERY_SERVICE,
                            BluetoothCacheMode::Uncached
                        )?,
                        cancel,
                        450
                    );
                    if uncached.Status()? != GattCommunicationStatus::Success {
                        return Ok(Vec::new());
                    }
                    Ok(uncached.Services()?.into_iter().collect())
                })()?;

                // Guard every returned GattDeviceService up front so an early `break` on
                // cancellation or any error still closes all open OS GATT sessions.
                let mut gatt_services: Vec<_> = services_res
                    .into_iter()
                    .map(|service| {
                        CloseGuard::new(service, |s: &GattDeviceService| {
                            let _ = s.Close();
                        })
                    })
                    .collect();

                type GuardedService = CloseGuard<GattDeviceService, fn(&GattDeviceService)>;
                type NotifyCharEntry = (GattCharacteristic, u16, bool);
                let mut samples: Vec<BleBatterySample> = Vec::new();
                let mut notify_services: Vec<(GuardedService, Vec<NotifyCharEntry>)> = Vec::new();
                let already_subscribed = ble_notify_registry()
                    .lock()
                    .is_ok_and(|reg| reg.subscriptions.contains_key(&base_id));

                for service in gatt_services.drain(..) {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let service_handle = service.AttributeHandle().unwrap_or(u16::MAX);
                    let chars_res = (|| -> windows::core::Result<Vec<GattCharacteristic>> {
                        let cached = winrt_wait!(
                            service.GetCharacteristicsForUuidWithCacheModeAsync(
                                BATTERY_LEVEL,
                                BluetoothCacheMode::Cached
                            )?,
                            cancel,
                            200
                        );
                        if cached.Status()? == GattCommunicationStatus::Success {
                            let list: Vec<_> = cached.Characteristics()?.into_iter().collect();
                            if !list.is_empty() {
                                return Ok(list);
                            }
                        }
                        let uncached = winrt_wait!(
                            service.GetCharacteristicsForUuidWithCacheModeAsync(
                                BATTERY_LEVEL,
                                BluetoothCacheMode::Uncached
                            )?,
                            cancel,
                            350
                        );
                        if uncached.Status()? != GattCommunicationStatus::Success {
                            return Ok(Vec::new());
                        }
                        Ok(uncached.Characteristics()?.into_iter().collect())
                    })();
                    let Ok(characteristics) = chars_res else {
                        continue;
                    };
                    let mut service_notify_chars: Vec<(GattCharacteristic, u16, bool)> = Vec::new();
                    for characteristic in characteristics {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let char_handle = characteristic.AttributeHandle().unwrap_or(u16::MAX);
                        let label_hint = characteristic
                            .UserDescription()
                            .ok()
                            .map(|s| s.to_string_lossy().trim().to_owned())
                            .filter(|s| !s.is_empty());
                        let props = characteristic
                            .CharacteristicProperties()
                            .unwrap_or(GattCharacteristicProperties::Read);
                        let can_read = (props.0 & GattCharacteristicProperties::Read.0) != 0;
                        let can_notify = (props.0 & GattCharacteristicProperties::Notify.0) != 0;
                        let can_indicate =
                            (props.0 & GattCharacteristicProperties::Indicate.0) != 0;

                        let uncached_level = if can_read {
                            read_gatt_characteristic_level(
                                &characteristic,
                                BluetoothCacheMode::Uncached,
                                cancel,
                                250,
                            )
                        } else {
                            None
                        };
                        let level = if let Some(lvl) = uncached_level {
                            Some(lvl)
                        } else {
                            let cached_level = if can_read {
                                read_gatt_characteristic_level(
                                    &characteristic,
                                    BluetoothCacheMode::Cached,
                                    cancel,
                                    200,
                                )
                            } else {
                                None
                            };
                            let notified_level = lookup_ble_notified_level(&base_id, char_handle);
                            if (can_notify || can_indicate) && !already_subscribed {
                                service_notify_chars.push((
                                    characteristic,
                                    char_handle,
                                    can_notify,
                                ));
                            }
                            // Prefer a live notified sample over a cached value when available.
                            notified_level.or(cached_level)
                        };
                        if let Some(level) = level {
                            samples.push(BleBatterySample {
                                service_handle,
                                char_handle,
                                level,
                                label_hint,
                            });
                        }
                    }
                    if !service_notify_chars.is_empty() {
                        let raw_service = service.into_inner();
                        let guarded = CloseGuard::new(
                            raw_service,
                            (|s: &GattDeviceService| {
                                let _ = s.Close();
                            }) as fn(&GattDeviceService),
                        );
                        notify_services.push((guarded, service_notify_chars));
                    }
                }

                // Subscribe to standard GATT notifications for characteristics where uncached
                // reads failed (cache-only HOGP mice and notify-only BLE peripherals).
                if !notify_services.is_empty() && !already_subscribed {
                    let can_add = ble_notify_registry()
                        .lock()
                        .is_ok_and(|reg| reg.subscriptions.len() < MAX_BLE_NOTIFY_DEVICES);
                    if can_add {
                        let initial_seq = ble_notify_signal().0.lock().map_or(0, |guard| *guard);
                        let disconnected = Arc::new(AtomicBool::new(false));
                        let disc_flag = Arc::clone(&disconnected);
                        let conn_token = device
                            .ConnectionStatusChanged(&TypedEventHandler::<
                                BluetoothLEDevice,
                                IInspectable,
                            >::new(
                                move |sender, _| {
                                    if let Some(dev) = sender.as_ref()
                                        && dev.ConnectionStatus().ok()
                                            != Some(BluetoothConnectionStatus::Connected)
                                    {
                                        disc_flag.store(true, Ordering::Release);
                                    }
                                    BLE_EVENT_DIRTY.store(true, Ordering::Release);
                                    Ok(())
                                },
                            ))
                            .ok();

                        let mut held_services: Vec<GattDeviceService> = Vec::new();
                        let mut held_chars: Vec<(GattCharacteristic, i64)> = Vec::new();
                        let mut wait_handles: Vec<(u16, u16)> = Vec::new();
                        for (svc_guard, chars) in notify_services {
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            let svc_handle = svc_guard.AttributeHandle().unwrap_or(u16::MAX);
                            let mut subscribed_any = false;
                            for (ch, ch_handle, is_notify) in chars {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let key_for_cb = base_id.clone();
                                let token = ch.ValueChanged(&TypedEventHandler::<
                                    GattCharacteristic,
                                    GattValueChangedEventArgs,
                                >::new(
                                    move |_, args| {
                                        if let Some(ev) = args.as_ref()
                                            && let Ok(buf) = ev.CharacteristicValue()
                                            && let Ok(len) = buf.Length()
                                            && len > 0
                                            && len <= 8
                                            && let Ok(reader) = DataReader::FromBuffer(&buf)
                                        {
                                            let mut bytes = vec![0u8; len as usize];
                                            if reader.ReadBytes(&mut bytes).is_ok()
                                                && let Some(level) =
                                                    parse_gatt_battery_level(&bytes)
                                            {
                                                record_ble_notified_level(
                                                    &key_for_cb,
                                                    ch_handle,
                                                    level,
                                                );
                                            }
                                        }
                                        Ok(())
                                    },
                                ));
                                let Ok(token) = token else {
                                    continue;
                                };
                                let cccd = if is_notify {
                                    GattClientCharacteristicConfigurationDescriptorValue::Notify
                                } else {
                                    GattClientCharacteristicConfigurationDescriptorValue::Indicate
                                };
                                let sub_ok = (|| -> windows::core::Result<bool> {
                                    let status = winrt_wait!(
                                        ch.WriteClientCharacteristicConfigurationDescriptorAsync(
                                            cccd
                                        )?,
                                        cancel,
                                        250
                                    );
                                    Ok(status == GattCommunicationStatus::Success)
                                })()
                                .unwrap_or(false);
                                if sub_ok {
                                    subscribed_any = true;
                                    if !samples.iter().any(|s| s.char_handle == ch_handle) {
                                        wait_handles.push((svc_handle, ch_handle));
                                    }
                                    held_chars.push((ch, token));
                                } else {
                                    let _ = ch.RemoveValueChanged(token);
                                }
                            }
                            if subscribed_any {
                                held_services.push(svc_guard.into_inner());
                            }
                        }

                        if !held_chars.is_empty() {
                            let owned_device = device.into_inner();
                            if let Ok(mut reg) = ble_notify_registry().lock() {
                                reg.subscriptions.insert(
                                    base_id.clone(),
                                    BleDeviceSubscriptions {
                                        device: owned_device,
                                        conn_token,
                                        disconnected,
                                        services: held_services,
                                        chars: held_chars,
                                    },
                                );
                            }
                            // For notify-only characteristics where neither uncached nor cached
                            // reads produced a value, wait briefly for an immediate notification.
                            for (svc_handle, ch_handle) in wait_handles {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                if let Some(level) = wait_for_ble_notify_level(
                                    &base_id,
                                    ch_handle,
                                    initial_seq,
                                    180,
                                    cancel,
                                ) {
                                    samples.push(BleBatterySample {
                                        service_handle: svc_handle,
                                        char_handle: ch_handle,
                                        level,
                                        label_hint: None,
                                    });
                                }
                            }
                        } else if let Some(token) = conn_token {
                            let _ = device.RemoveConnectionStatusChanged(token);
                        }
                    }
                }

                if samples.is_empty() || is_ignored_wired_device(&name) {
                    return Ok(Vec::new());
                }

                let container_hid = info_container.as_deref().and_then(|c| hid_meta.get(c));
                let (vid, pid) = container_hid
                    .map(|m| (m.vid, m.pid))
                    .or_else(|| parse_vid_pid_from_instance(&dev_id_str))
                    .unwrap_or((0, 0));
                let hints = crate::wireless_vendors_ext::DeviceClassificationHints {
                    ble_appearance,
                    hid_usage: container_hid.and_then(|m| m.usage),
                    ..Default::default()
                };
                let kind = crate::wireless_vendors_ext::classify_wireless_device_kind_with_hints(
                    vid,
                    pid,
                    &name,
                    BatterySource::BluetoothGatt,
                    &dev_id_str,
                    hints,
                );
                Ok(build_ble_gatt_readings(&base_id, &name, kind, samples))
            };
            if let Ok(items) = per_device() {
                for item in items {
                    published += 1;
                    emit(item);
                }
            }
        }
        prune_ble_notify_registry(&connected_keys);
        Ok(published)
    })();
    if initialized {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    result.ok()
}

/// BLE GATT provider. Live readings are emitted progressively by [`ble_gatt_readings`];
/// the returned vector only ever holds the stale registry fallback used when the runtime
/// enumeration API itself is unavailable.
pub fn probe_ble_gatt(cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) -> Vec<WirelessReading> {
    probe_ble_gatt_with_hid(cancel, &[], emit)
}

/// Same as [`probe_ble_gatt`] with pre-enumerated HID container metadata.
pub fn probe_ble_gatt_with_hid(
    cancel: &AtomicBool,
    hid_devices: &[HidDevice],
    emit: &dyn Fn(WirelessReading),
) -> Vec<WirelessReading> {
    if ble_gatt_readings_with_hid(cancel, hid_devices, emit).is_some() {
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
// Property extraction helpers (SetupDi + WinRT IPropertyValue)
// ---------------------------------------------------------------------------

fn prop_u8(
    props: &windows_collections::IMapView<windows::core::HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<u8> {
    use windows::Foundation::IPropertyValue;
    use windows::core::{HSTRING, Interface};

    let val: IPropertyValue = props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()?;
    val.GetUInt8()
        .ok()
        .or_else(|| val.GetUInt16().ok().and_then(|v| u8::try_from(v).ok()))
        .or_else(|| val.GetUInt32().ok().and_then(|v| u8::try_from(v).ok()))
        .or_else(|| val.GetInt32().ok().and_then(|v| u8::try_from(v).ok()))
}

fn prop_u16(
    props: &windows_collections::IMapView<windows::core::HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<u16> {
    use windows::Foundation::IPropertyValue;
    use windows::core::{HSTRING, Interface};

    let val: IPropertyValue = props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()?;
    val.GetUInt16()
        .ok()
        .or_else(|| val.GetUInt32().ok().and_then(|v| u16::try_from(v).ok()))
        .or_else(|| val.GetInt32().ok().and_then(|v| u16::try_from(v).ok()))
}

fn prop_bool(
    props: &windows_collections::IMapView<windows::core::HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<bool> {
    use windows::Foundation::IPropertyValue;
    use windows::core::{HSTRING, Interface};

    let val: IPropertyValue = props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()?;
    val.GetBoolean().ok()
}

fn prop_string(
    props: &windows_collections::IMapView<windows::core::HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<String> {
    use windows::Foundation::IPropertyValue;
    use windows::core::{HSTRING, Interface};

    let val: IPropertyValue = props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()?;
    let text = val.GetString().ok()?.to_string_lossy().trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn format_guid_upper(guid: windows::core::GUID) -> Option<String> {
    let tail: String = guid.data4[2..].iter().map(|b| format!("{b:02X}")).collect();
    let text = format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{tail}",
        guid.data1, guid.data2, guid.data3, guid.data4[0], guid.data4[1]
    );
    (text != "00000000-0000-0000-0000-000000000000").then_some(text)
}

fn prop_guid_upper(
    props: &windows_collections::IMapView<windows::core::HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<String> {
    use windows::Foundation::IPropertyValue;
    use windows::core::{HSTRING, Interface};

    let val: IPropertyValue = props.Lookup(&HSTRING::from(key)).ok()?.cast().ok()?;
    if let Ok(guid) = val.GetGuid() {
        return format_guid_upper(guid);
    }
    let text = val.GetString().ok()?.to_string_lossy();
    let trimmed = text
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .to_ascii_uppercase();
    (trimmed.len() == 36 && trimmed != "00000000-0000-0000-0000-000000000000").then_some(trimmed)
}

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

pub fn parse_devprop_u16(prop_type: u32, bytes: &[u8]) -> Option<u16> {
    match (prop_type, bytes) {
        (DEVPROP_TYPE_UINT16, &[a, b]) => Some(u16::from_le_bytes([a, b])),
        (DEVPROP_TYPE_UINT32, &[a, b, c, d]) => {
            u16::try_from(u32::from_le_bytes([a, b, c, d])).ok()
        }
        _ => None,
    }
}

pub fn parse_devprop_u32(prop_type: u32, bytes: &[u8]) -> Option<u32> {
    match (prop_type, bytes) {
        (DEVPROP_TYPE_UINT32, &[a, b, c, d]) => Some(u32::from_le_bytes([a, b, c, d])),
        (DEVPROP_TYPE_UINT16, &[a, b]) => Some(u32::from(u16::from_le_bytes([a, b]))),
        (DEVPROP_TYPE_BYTE, &[byte]) => Some(u32::from(byte)),
        _ => None,
    }
}

fn setupdi_prop_u16(info_set: Handle, devinfo: &SpDevinfoData, key: &DevPropKey) -> Option<u16> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 8];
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
    ok.then(|| parse_devprop_u16(prop_type, buffer.get(..required as usize)?))
        .flatten()
}

fn setupdi_prop_u32(info_set: Handle, devinfo: &SpDevinfoData, key: &DevPropKey) -> Option<u32> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 8];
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
    ok.then(|| parse_devprop_u32(prop_type, buffer.get(..required as usize)?))
        .flatten()
}

fn setupdi_prop_guid(
    info_set: Handle,
    devinfo: &SpDevinfoData,
    key: &DevPropKey,
) -> Option<String> {
    let mut prop_type = 0u32;
    let mut required = 0u32;
    let mut buffer = [0u8; 16];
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

pub fn setupdi_prop_is_present(info_set: Handle, devinfo: &SpDevinfoData) -> Option<bool> {
    setupdi_prop_bool(info_set, devinfo, &DEVPKEY_DEVICE_IS_PRESENT)
}

pub fn setupdi_prop_is_connected(info_set: Handle, devinfo: &SpDevinfoData) -> Option<bool> {
    setupdi_prop_bool(info_set, devinfo, &DEVPKEY_DEVICE_IS_CONNECTED)
}

/// `DEVPKEY_Device_ContainerId` as an upper-case `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`.
pub fn setupdi_prop_container(info_set: Handle, devinfo: &SpDevinfoData) -> Option<String> {
    setupdi_prop_guid(info_set, devinfo, &DEVPKEY_DEVICE_CONTAINER_ID)
}

/// Reads a percentage (and optional charging state) from any standard Bluetooth or
/// per-device PnP battery property:
/// 1. `DEVPKEY_Bluetooth_Battery` (`{104EA319-...}, 2`)
/// 2. `PKEY_Devices_BatteryLife` (`{49CD1F76-...}, 10`)
/// 3. `PKEY_Devices_BatteryPlusCharging` (`{49CD1F76-...}, 22`)
fn setupdi_prop_battery_with_charging(
    info_set: Handle,
    devinfo: &SpDevinfoData,
) -> Option<(i32, bool)> {
    let read_raw = |key: &DevPropKey| -> Option<(u32, [u8; 8], usize)> {
        let mut prop_type = 0u32;
        let mut required = 0u32;
        let mut buffer = [0u8; 8];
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
        let len = usize::try_from(required).ok()?;
        (ok && len <= buffer.len()).then_some((prop_type, buffer, len))
    };

    let plus_charging = read_raw(&DEVPKEY_DEVICE_BATTERY_PLUS_CHARGING)
        .and_then(|(ty, buf, len)| parse_battery_plus_charging_property(ty, &buf[..len]));
    if let Some((ty, buf, len)) = read_raw(&DEVPKEY_BLUETOOTH_BATTERY)
        && let Some(level) = parse_bluetooth_battery_property(ty, &buf[..len])
    {
        return Some((level, plus_charging.is_some_and(|(_, chg)| chg)));
    }
    if let Some((ty, buf, len)) = read_raw(&DEVPKEY_DEVICE_BATTERY_LIFE)
        && let Some(level) = parse_bluetooth_battery_property(ty, &buf[..len])
    {
        return Some((level, plus_charging.is_some_and(|(_, chg)| chg)));
    }
    plus_charging
}

pub fn setupdi_prop_bluetooth_battery(info_set: Handle, devinfo: &SpDevinfoData) -> Option<i32> {
    setupdi_prop_battery_with_charging(info_set, devinfo).map(|(level, _)| level)
}

pub fn parse_bluetooth_battery_property(prop_type: u32, bytes: &[u8]) -> Option<i32> {
    let value = match (prop_type, bytes) {
        (DEVPROP_TYPE_BYTE, [byte]) => u32::from(*byte),
        (DEVPROP_TYPE_UINT32, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
        _ => return None,
    };
    (value <= 100).then_some(value.cast_signed())
}

/// Parses `PKEY_Devices_BatteryPlusCharging` (`0..=100` discharging, `101..=200` charging
/// at `value - 100`, `>= 201` unknown).
pub fn parse_battery_plus_charging_value(raw: u32) -> Option<(i32, bool)> {
    if raw <= 100 {
        Some((raw.cast_signed(), false))
    } else if raw <= 200 {
        Some(((raw - 100).cast_signed(), true))
    } else {
        None
    }
}

pub fn parse_battery_plus_charging_property(prop_type: u32, bytes: &[u8]) -> Option<(i32, bool)> {
    let value = match (prop_type, bytes) {
        (DEVPROP_TYPE_BYTE, [byte]) => u32::from(*byte),
        (DEVPROP_TYPE_UINT32, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
        _ => return None,
    };
    parse_battery_plus_charging_value(value)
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
        "BTH\\",
        "HID\\{00001812-",
        "HID\\{00001124-",
        "HID\\BTH",
    ]
    .iter()
    .any(|prefix| upper.starts_with(prefix))
}

fn is_root_bluetooth_dev_node(instance: &str) -> bool {
    let upper = instance.to_ascii_uppercase();
    (upper.starts_with("BTHENUM\\DEV_") || upper.starts_with("BTHLE\\DEV_")) && !upper.contains('{')
}

fn needs_bluetooth_description(friendly: Option<&str>) -> bool {
    let Some(friendly) = friendly else {
        return true;
    };
    let cleaned = crate::wireless_vendors_ext::clean_bluetooth_device_name(friendly);
    cleaned.is_empty()
        || crate::wireless_vendors_ext::is_generic_bluetooth_node_name(friendly)
        || crate::wireless_vendors_ext::is_generic_bluetooth_node_name(&cleaned)
}

// ---------------------------------------------------------------------------
// Container-aware Bluetooth PnP + AEP topology
// ---------------------------------------------------------------------------

/// One present PnP node relevant to Bluetooth battery reporting.
pub struct BtPnpNode {
    pub(crate) instance: String,
    pub(crate) container: Option<String>,
    pub(crate) connected: Option<bool>,
    pub(crate) battery: Option<i32>,
    pub(crate) charging: bool,
    pub(crate) name: Option<String>,
    pub(crate) address: Option<u64>,
    pub(crate) cod: Option<u32>,
    pub(crate) class_guid: Option<String>,
    pub(crate) vid: u16,
    pub(crate) pid: u16,
}

/// One connected Bluetooth Association Endpoint (AEP) or AEP Container snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AepDeviceRecord {
    pub id: String,
    pub name: String,
    pub container: Option<String>,
    pub address: Option<u64>,
    pub connected: Option<bool>,
    pub battery: Option<i32>,
    pub charging: bool,
    pub cod_parts: Option<(u8, u8)>,
    pub ble_appearance: Option<u16>,
    /// `true` for container-level objects (`AssociationEndpointContainer`) which must only
    /// supply battery values for containers already verified as connected.
    pub is_container_object: bool,
}

/// Physical link state, identity, display name, and classification metadata of every
/// physical Bluetooth device, aggregated across all PnP functions and AEPs sharing one
/// `ContainerId`.
#[derive(Default)]
pub struct BtTopology {
    pub(crate) nodes: Vec<BtPnpNode>,
    /// `container -> any function reports IsConnected == true` (`Some(false)` when only
    /// disconnected answers were seen, absent when nothing was reported).
    pub(crate) container_connected: HashMap<String, bool>,
    pub(crate) container_address: HashMap<String, u64>,
    /// `container -> (priority, cleaned_name)` where lower priority is better:
    /// 0 = root `\DEV_` or AEP non-generic friendly name, 1 = non-generic sibling friendly
    /// name, 2 = root `\DEV_` non-generic description, 3 = generic fallback.
    pub(crate) container_name: HashMap<String, (u8, String)>,
    pub(crate) container_cod: HashMap<String, u32>,
    pub(crate) container_cod_parts: HashMap<String, (u8, u8)>,
    pub(crate) container_appearance: HashMap<String, u16>,
    pub(crate) container_class_guid: HashMap<String, String>,
    pub(crate) container_hid_usage: HashMap<String, (u16, u16)>,
    pub(crate) container_vid_pid: HashMap<String, (u16, u16)>,
    /// Whether any node in the container exposes an HFP/HSP/A2DP/AVRCP audio service UUID.
    pub(crate) container_has_audio_service: HashSet<String>,
    /// Container-level or AEP-level battery fallback when the battery sits on an AEP /
    /// container object rather than a SetupDi devnode.
    pub(crate) container_battery: HashMap<String, (i32, bool)>,
    /// Connected AEPs that have a battery value but no `ContainerId` (keyed by address/id).
    pub(crate) standalone_aep_batteries: Vec<AepDeviceRecord>,
}

impl BtTopology {
    fn record_container_name(&mut self, container: &str, priority: u8, raw_name: &str) {
        let cleaned = crate::wireless_vendors_ext::clean_bluetooth_device_name(raw_name);
        if cleaned.is_empty() {
            return;
        }
        let eff_priority = if crate::wireless_vendors_ext::is_generic_bluetooth_node_name(&cleaned)
        {
            priority.max(3)
        } else {
            priority
        };
        let replace = self
            .container_name
            .get(container)
            .is_none_or(|(existing_prio, _)| eff_priority < *existing_prio);
        if replace {
            self.container_name
                .insert(container.to_owned(), (eff_priority, cleaned));
        }
    }

    pub(crate) fn apply_hid_metadata(&mut self, hid_meta: &HashMap<String, HidContainerMeta>) {
        for (container, meta) in hid_meta {
            if let Some(usage) = meta.usage {
                self.container_hid_usage
                    .entry(container.clone())
                    .or_insert(usage);
            }
            if meta.vid != 0 && meta.pid != 0 {
                self.container_vid_pid
                    .entry(container.clone())
                    .or_insert((meta.vid, meta.pid));
            }
        }
    }

    pub(crate) fn address_of(&self, node: &BtPnpNode) -> Option<u64> {
        node.address
            .or_else(|| bt_address_from_instance(&node.instance))
            .or_else(|| {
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

    pub(crate) fn best_name_for_node(&self, node: &BtPnpNode) -> String {
        if let Some(container) = &node.container
            && let Some((prio, name)) = self.container_name.get(container)
            && *prio < 3
        {
            return name.clone();
        }
        if let Some(own) = &node.name {
            let cleaned = crate::wireless_vendors_ext::clean_bluetooth_device_name(own);
            if !cleaned.is_empty()
                && !crate::wireless_vendors_ext::is_generic_bluetooth_node_name(&cleaned)
            {
                return cleaned;
            }
        }
        if let Some(container) = &node.container
            && let Some((_, name)) = self.container_name.get(container)
        {
            return name.clone();
        }
        let raw = node
            .name
            .clone()
            .unwrap_or_else(|| normalize_name(&node.instance));
        crate::wireless_vendors_ext::clean_bluetooth_device_name(&raw)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn classify_for_container(
        &self,
        container: Option<&str>,
        vid: u16,
        pid: u16,
        name: &str,
        instance_or_id: &str,
        cod: Option<u32>,
        class_guid: Option<&str>,
    ) -> WirelessDeviceKind {
        let (eff_vid, eff_pid) = if vid != 0 && pid != 0 {
            (vid, pid)
        } else if let Some(c) = container
            && let Some(&(cv, cp)) = self.container_vid_pid.get(c)
        {
            (cv, cp)
        } else {
            (vid, pid)
        };
        let eff_cod = cod.or_else(|| container.and_then(|c| self.container_cod.get(c).copied()));
        let eff_cod_parts = container.and_then(|c| self.container_cod_parts.get(c).copied());
        let eff_appearance = container.and_then(|c| self.container_appearance.get(c).copied());
        let eff_hid_usage = container.and_then(|c| self.container_hid_usage.get(c).copied());
        let eff_class_guid = class_guid.or_else(|| {
            container.and_then(|c| self.container_class_guid.get(c).map(String::as_str))
        });

        let hints = crate::wireless_vendors_ext::DeviceClassificationHints {
            ble_appearance: eff_appearance,
            bluetooth_cod: eff_cod,
            bluetooth_cod_parts: eff_cod_parts,
            hid_usage: eff_hid_usage,
            pnp_class_guid: eff_class_guid,
        };
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind_with_hints(
            eff_vid,
            eff_pid,
            name,
            BatterySource::Bluetooth,
            instance_or_id,
            hints,
        );
        if kind != WirelessDeviceKind::Other {
            return kind;
        }
        if container.is_some_and(|c| self.container_has_audio_service.contains(c)) {
            return WirelessDeviceKind::Headphones;
        }
        WirelessDeviceKind::Other
    }
}

/// Merges AEP and AEP-Container snapshots into `topology` by `ContainerId` (falling back
/// to standalone connected AEP battery entries when no container id is present).
pub fn merge_aep_into_topology(topology: &mut BtTopology, records: Vec<AepDeviceRecord>) {
    for record in records {
        if let Some(container) = record.container.as_deref() {
            let key = container.to_ascii_uppercase();
            if key == LOCAL_MACHINE_CONTAINER {
                continue;
            }
            if record.is_container_object {
                // Container objects only enrich containers already present in the Bluetooth
                // topology; never fabricate a disconnected entry from a container alone.
                if !topology.container_connected.contains_key(&key)
                    && !topology.container_address.contains_key(&key)
                {
                    continue;
                }
                if !record.name.trim().is_empty() {
                    topology.record_container_name(&key, 1, &record.name);
                }
                if let Some(level) = record.battery {
                    topology
                        .container_battery
                        .entry(key)
                        .or_insert((level, record.charging));
                }
                continue;
            }
            if let Some(state) = record.connected {
                let entry = topology
                    .container_connected
                    .entry(key.clone())
                    .or_insert(false);
                *entry |= state;
            }
            if let Some(address) = record.address {
                topology
                    .container_address
                    .entry(key.clone())
                    .or_insert(address);
            }
            if !record.name.trim().is_empty() {
                topology.record_container_name(&key, 0, &record.name);
            }
            if let Some(parts) = record.cod_parts {
                topology
                    .container_cod_parts
                    .entry(key.clone())
                    .or_insert(parts);
            }
            if let Some(app) = record.ble_appearance.filter(|&v| v != 0) {
                topology
                    .container_appearance
                    .entry(key.clone())
                    .or_insert(app);
            }
            if let Some(level) = record.battery
                && record.connected == Some(true)
            {
                topology
                    .container_battery
                    .insert(key, (level, record.charging));
            }
        } else if !record.is_container_object
            && record.connected == Some(true)
            && record.battery.is_some()
        {
            topology.standalone_aep_batteries.push(record);
        }
    }
}

fn instance_has_bluetooth_audio_uuid(instance: &str) -> bool {
    let upper = instance.to_ascii_uppercase();
    [
        "BTHHFENUM\\",
        "BTHA2DP\\",
        "00001108",
        "0000111E",
        "0000111F",
        "0000110B",
        "0000110D",
        "0000110E",
    ]
    .iter()
    .any(|token| upper.contains(token))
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
    for index in 0..4096u32 {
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
        let battery_info = setupdi_prop_battery_with_charging(set, &devinfo);
        let Some(instance) = setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_INSTANCE_ID) else {
            continue;
        };
        if battery_info.is_none() && !is_bluetooth_instance(&instance) {
            continue;
        }
        let container = setupdi_prop_container(set, &devinfo)
            .filter(|c| !c.eq_ignore_ascii_case(LOCAL_MACHINE_CONTAINER));
        let connected = setupdi_prop_is_connected(set, &devinfo);
        let friendly = setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_FRIENDLY_NAME);
        // A usable friendly name already wins over this node's description.
        // Generic names still need the description for container-name resolution.
        let desc = needs_bluetooth_description(friendly.as_deref())
            .then(|| setupdi_prop_string(set, &devinfo, &DEVPKEY_DEVICE_DESC))
            .flatten();
        let address = bt_address_from_instance(&instance).or_else(|| {
            setupdi_prop_string(set, &devinfo, &DEVPKEY_BLUETOOTH_DEVICE_ADDRESS)
                .and_then(|s| parse_bt_address_str(&s))
        });
        let cod =
            setupdi_prop_u32(set, &devinfo, &DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE).filter(|&v| v != 0);
        let class_guid = setupdi_prop_guid(set, &devinfo, &DEVPKEY_DEVICE_CLASS_GUID);
        let (vid, pid) = setupdi_prop_u16(set, &devinfo, &DEVPKEY_BLUETOOTH_VENDOR_ID)
            .filter(|&vendor| vendor != 0)
            .and_then(|vendor| {
                setupdi_prop_u16(set, &devinfo, &DEVPKEY_BLUETOOTH_PRODUCT_ID)
                    .map(|product| (vendor, product))
            })
            .filter(|&(v, p)| v != 0 && p != 0)
            .or_else(|| parse_vid_pid_from_instance(&instance))
            .unwrap_or((0, 0));

        let is_root = is_root_bluetooth_dev_node(&instance);
        if let Some(container) = &container {
            if let Some(state) = connected {
                let entry = topology
                    .container_connected
                    .entry(container.clone())
                    .or_insert(false);
                *entry |= state;
            }
            if let Some(addr) = address {
                topology
                    .container_address
                    .entry(container.clone())
                    .or_insert(addr);
            }
            if let Some(ref f) = friendly {
                topology.record_container_name(container, if is_root { 0 } else { 1 }, f);
            }
            if let Some(ref d) = desc {
                topology.record_container_name(container, if is_root { 2 } else { 3 }, d);
            }
            if let Some(c) = cod {
                topology.container_cod.entry(container.clone()).or_insert(c);
            }
            if let Some(ref guid) = class_guid
                && crate::wireless_vendors_ext::classify_pnp_class_guid(guid).is_some()
            {
                topology
                    .container_class_guid
                    .entry(container.clone())
                    .or_insert_with(|| guid.clone());
            }
            if vid != 0 && pid != 0 {
                topology
                    .container_vid_pid
                    .entry(container.clone())
                    .or_insert((vid, pid));
            }
            if instance_has_bluetooth_audio_uuid(&instance) {
                topology
                    .container_has_audio_service
                    .insert(container.clone());
            }
        }
        let (battery, charging) = match battery_info {
            Some((level, chg)) => (Some(level), chg),
            None => (None, false),
        };
        topology.nodes.push(BtPnpNode {
            instance,
            container,
            connected,
            battery,
            charging,
            name: friendly.or(desc),
            address,
            cod,
            class_guid,
            vid,
            pid,
        });
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    Some(topology)
}

/// Queries connected Classic Bluetooth and BLE Association Endpoints (AEPs) plus present
/// AEP Containers for per-device battery properties, Class of Device, BLE Appearance,
/// and container bindings.
fn query_bluetooth_aep_records(cancel: &AtomicBool) -> Vec<AepDeviceRecord> {
    use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::HSTRING;
    use windows_collections::IIterable;

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
        return Vec::new();
    }
    let initialized = hr.is_ok();
    ensure_bluetooth_watcher_started();

    let mut out = Vec::new();
    let _ = (|| -> windows::core::Result<()> {
        let aep_filter = HSTRING::from(
            "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" \
             OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\") \
             AND System.Devices.Aep.IsConnected:=System.StructuredQueryType.Boolean#True",
        );
        let aep_props: IIterable<HSTRING> = vec![
            HSTRING::from("System.Devices.Aep.ContainerId"),
            HSTRING::from("System.Devices.Aep.DeviceAddress"),
            HSTRING::from("System.Devices.Aep.IsConnected"),
            HSTRING::from("{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2"),
            HSTRING::from("System.Devices.BatteryLife"),
            HSTRING::from("System.Devices.BatteryPlusCharging"),
            HSTRING::from("System.Devices.Aep.Bluetooth.Cod.Major"),
            HSTRING::from("System.Devices.Aep.Bluetooth.Cod.Minor"),
            HSTRING::from("System.Devices.Aep.Bluetooth.Le.Appearance"),
        ]
        .into();
        let aeps = winrt_wait!(
            DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &aep_filter,
                &aep_props,
                DeviceInformationKind::AssociationEndpoint,
            )?,
            cancel,
            400
        );
        for info in aeps {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(id_h) = info.Id() else { continue };
            let id = id_h.to_string_lossy();
            let name = info.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
            let Ok(props) = info.Properties() else {
                continue;
            };
            let connected = prop_bool(&props, "System.Devices.Aep.IsConnected");
            let container = prop_guid_upper(&props, "System.Devices.Aep.ContainerId")
                .filter(|c| !c.eq_ignore_ascii_case(LOCAL_MACHINE_CONTAINER));
            let address = prop_string(&props, "System.Devices.Aep.DeviceAddress")
                .and_then(|s| parse_bt_address_str(&s))
                .or_else(|| bt_address_from_instance(&id));
            let plus_charging = prop_u8(&props, "System.Devices.BatteryPlusCharging")
                .and_then(|v| parse_battery_plus_charging_value(u32::from(v)));
            let direct_level = prop_u8(&props, "{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2")
                .filter(|&v| v <= 100)
                .or_else(|| prop_u8(&props, "System.Devices.BatteryLife").filter(|&v| v <= 100))
                .map(i32::from);
            let (battery, charging) = match (direct_level, plus_charging) {
                (Some(level), Some((_, chg))) => (Some(level), chg),
                (Some(level), None) => (Some(level), false),
                (None, Some((level, chg))) => (Some(level), chg),
                (None, None) => (None, false),
            };
            let cod_parts = prop_u8(&props, "System.Devices.Aep.Bluetooth.Cod.Major")
                .zip(prop_u8(&props, "System.Devices.Aep.Bluetooth.Cod.Minor"));
            let ble_appearance =
                prop_u16(&props, "System.Devices.Aep.Bluetooth.Le.Appearance").filter(|&v| v != 0);
            out.push(AepDeviceRecord {
                id,
                name,
                container,
                address,
                connected,
                battery,
                charging,
                cod_parts,
                ble_appearance,
                is_container_object: false,
            });
        }

        // Also check AEP Containers for per-device battery properties (e.g., headsets or
        // peripherals whose battery is published on the container rather than a child node).
        if !cancel.load(Ordering::Relaxed) {
            let container_filter = HSTRING::from("");
            let container_props: IIterable<HSTRING> = vec![
                HSTRING::from("System.Devices.BatteryLife"),
                HSTRING::from("System.Devices.BatteryPlusCharging"),
                HSTRING::from("{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2"),
            ]
            .into();
            if let Ok(op) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &container_filter,
                &container_props,
                DeviceInformationKind::AssociationEndpointContainer,
            ) && let Ok(containers) =
                (|| -> windows::core::Result<_> { Ok(winrt_wait!(op, cancel, 250)) })()
            {
                for info in containers {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(id_h) = info.Id() else { continue };
                    let raw_id = id_h.to_string_lossy();
                    let container_guid = raw_id
                        .trim()
                        .trim_start_matches('{')
                        .trim_end_matches('}')
                        .to_ascii_uppercase();
                    if container_guid.len() != 36
                        || container_guid == LOCAL_MACHINE_CONTAINER
                        || container_guid == "00000000-0000-0000-0000-000000000000"
                    {
                        continue;
                    }
                    let Ok(props) = info.Properties() else {
                        continue;
                    };
                    let plus_charging = prop_u8(&props, "System.Devices.BatteryPlusCharging")
                        .and_then(|v| parse_battery_plus_charging_value(u32::from(v)));
                    let direct_level = prop_u8(&props, "{104ea319-6ee2-4701-bd47-8ddbf425bbe5} 2")
                        .filter(|&v| v <= 100)
                        .or_else(|| {
                            prop_u8(&props, "System.Devices.BatteryLife").filter(|&v| v <= 100)
                        })
                        .map(i32::from);
                    let (battery, charging) = match (direct_level, plus_charging) {
                        (Some(level), Some((_, chg))) => (Some(level), chg),
                        (Some(level), None) => (Some(level), false),
                        (None, Some((level, chg))) => (Some(level), chg),
                        (None, None) => continue,
                    };
                    let name = info.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
                    out.push(AepDeviceRecord {
                        id: raw_id,
                        name,
                        container: Some(container_guid),
                        address: None,
                        connected: None,
                        battery,
                        charging,
                        cod_parts: None,
                        ble_appearance: None,
                        is_container_object: true,
                    });
                }
            }
        }
        Ok(())
    })();

    if initialized {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    out
}

/// Runtime cross-check of the physical link when PnP did not report `IsConnected`.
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
                350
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
                    350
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

/// Pure resolver converting a populated [`BtTopology`] into verified-live Bluetooth
/// battery readings. Resolves child-node batteries, container-level batteries, and
/// standalone AEP batteries using container-aggregated display names, Bluetooth MACs,
/// physical link states, and hardware classification metadata.
pub fn resolve_bluetooth_topology_readings(
    topology: &BtTopology,
    mut verify_connected: impl FnMut(u64) -> Option<bool>,
) -> (Vec<WirelessReading>, HashSet<String>) {
    let mut seen = HashSet::new();
    let mut readings = Vec::new();
    let mut checked: HashMap<u64, Option<bool>> = HashMap::new();

    // 1. SetupDi PnP nodes carrying a battery property (including child nodes like HFP
    // audio or BLE Battery Service nodes whose friendly name and MAC live on a sibling).
    for node in &topology.nodes {
        if readings.len() >= 32 {
            break;
        }
        let Some(level) = node.battery else {
            continue;
        };
        let connected = topology.connected(node).or_else(|| {
            let address = topology.address_of(node)?;
            *checked
                .entry(address)
                .or_insert_with(|| verify_connected(address))
        });
        if connected != Some(true) {
            continue;
        }
        let name = topology.best_name_for_node(node);
        if is_ignored_wired_device(&name) {
            continue;
        }
        let id = topology.physical_id(node);
        if !seen.insert(id.clone()) {
            continue;
        }
        let kind = topology.classify_for_container(
            node.container.as_deref(),
            node.vid,
            node.pid,
            &name,
            &node.instance,
            node.cod,
            node.class_guid.as_deref(),
        );
        readings.push(reading_with_meta(
            id,
            name,
            percent_01(level),
            true,
            node.charging,
            BatterySource::Bluetooth,
            kind,
            None,
        ));
    }

    // 2. Container-level or AEP-level battery properties for connected containers not
    // already covered by a PnP battery node.
    let mut container_keys: Vec<&String> = topology.container_battery.keys().collect();
    container_keys.sort();
    for container in container_keys {
        if readings.len() >= 32 {
            break;
        }
        let Some(&(level, charging)) = topology.container_battery.get(container) else {
            continue;
        };
        let connected = topology
            .container_connected
            .get(container)
            .copied()
            .or_else(|| {
                let address = topology.container_address.get(container).copied()?;
                *checked
                    .entry(address)
                    .or_insert_with(|| verify_connected(address))
            });
        if connected != Some(true) {
            continue;
        }
        let id = topology
            .container_address
            .get(container)
            .copied()
            .map_or_else(|| format!("bt-c:{container}"), bt_physical_id);
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = topology
            .container_name
            .get(container)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| "Bluetooth Device".to_owned());
        if is_ignored_wired_device(&name) {
            continue;
        }
        let kind = topology.classify_for_container(Some(container), 0, 0, &name, &id, None, None);
        readings.push(reading_with_meta(
            id,
            name,
            percent_01(level),
            true,
            charging,
            BatterySource::Bluetooth,
            kind,
            None,
        ));
    }

    // 3. Standalone connected AEPs with a battery property and no ContainerId.
    for record in &topology.standalone_aep_batteries {
        if readings.len() >= 32 {
            break;
        }
        let Some(level) = record.battery else {
            continue;
        };
        let id = record.address.map_or_else(
            || format!("bt-aep:{:08X}", fnv1a_u32(record.id.as_bytes())),
            bt_physical_id,
        );
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = crate::wireless_vendors_ext::clean_bluetooth_device_name(&record.name);
        if is_ignored_wired_device(&name) {
            continue;
        }
        let hints = crate::wireless_vendors_ext::DeviceClassificationHints {
            ble_appearance: record.ble_appearance,
            bluetooth_cod_parts: record.cod_parts,
            ..Default::default()
        };
        let kind = crate::wireless_vendors_ext::classify_wireless_device_kind_with_hints(
            0,
            0,
            &name,
            BatterySource::Bluetooth,
            &record.id,
            hints,
        );
        readings.push(reading_with_meta(
            id,
            name,
            percent_01(level),
            true,
            record.charging,
            BatterySource::Bluetooth,
            kind,
            None,
        ));
    }

    (readings, seen)
}

/// Reads Bluetooth battery percentages from PnP device properties
/// (`DEVPKEY_Bluetooth_Battery`, `PKEY_Devices_BatteryLife`,
/// `PKEY_Devices_BatteryPlusCharging`) and connected Association Endpoints / Containers,
/// resolving child-node batteries through their shared `ContainerId`. A reading is live
/// only when the physical link is verified (`DEVPKEY_Device_IsConnected` on the node or
/// any function in its `ContainerId`, or an AEP / runtime connection check).
pub fn bluetooth_pnp_readings(cancel: &AtomicBool) -> Vec<WirelessReading> {
    bluetooth_pnp_readings_with_hid(cancel, &[])
}

/// Same as [`bluetooth_pnp_readings`] with pre-enumerated HID container metadata for
/// classifying Bluetooth HID peripherals.
pub fn bluetooth_pnp_readings_with_hid(
    cancel: &AtomicBool,
    hid_devices: &[HidDevice],
) -> Vec<WirelessReading> {
    let Some(mut topology) = collect_bluetooth_topology(cancel) else {
        return Vec::new();
    };
    if !hid_devices.is_empty() {
        topology.apply_hid_metadata(&hid_container_metadata(hid_devices));
    }
    if !cancel.load(Ordering::Relaxed) {
        let aeps = query_bluetooth_aep_records(cancel);
        merge_aep_into_topology(&mut topology, aeps);
    }

    let mut winrt_checked: HashMap<u64, Option<bool>> = HashMap::new();
    let (mut readings, mut seen) = resolve_bluetooth_topology_readings(&topology, |address| {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let state = winrt_bluetooth_connected(address, cancel);
        winrt_checked.insert(address, state);
        state
    });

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
                // be emitted from the registry fallback as cached on fresh launch.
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
                    .unwrap_or_else(|| topology.best_name_for_node(node));
                let name = crate::wireless_vendors_ext::clean_bluetooth_device_name(&raw_name);
                if is_ignored_wired_device(&name) {
                    continue;
                }
                let kind = topology.classify_for_container(
                    node.container.as_deref(),
                    node.vid,
                    node.pid,
                    &name,
                    &full_instance,
                    node.cod,
                    node.class_guid.as_deref(),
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
            charging: false,
            name: None,
            address: None,
            cod: None,
            class_guid: None,
            vid: 0,
            pid: 0,
        }
    }

    /// Dual-mode devices expose `DEVPKEY_Bluetooth_Battery` on a PnP function whose own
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

    #[test]
    fn bluetooth_description_is_read_for_missing_or_generic_friendly_names() {
        assert!(needs_bluetooth_description(None));
        assert!(needs_bluetooth_description(Some("  ")));
        assert!(needs_bluetooth_description(Some(
            "Bluetooth Hands-Free Audio"
        )));
        assert!(!needs_bluetooth_description(Some(
            "Studio Headset Pro Stereo"
        )));
    }

    #[test]
    fn child_node_battery_resolves_parent_container_name_mac_and_kind() {
        let cid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        let mut topology = BtTopology::default();
        topology.container_connected.insert(cid.to_owned(), true);
        topology
            .container_address
            .insert(cid.to_owned(), 0x1122_3344_5566);
        topology.record_container_name(cid, 0, "Studio Headset Pro");
        topology.container_has_audio_service.insert(cid.to_owned());

        // Battery sits on a generic hands-free child node without a MAC or real name.
        let mut child = node(r"BTHHFENUM\BthHFPAudio\8&3A2B&0&97", Some(cid), None);
        child.battery = Some(74);
        child.name = Some("Bluetooth Hands-Free Audio".to_owned());
        topology.nodes.push(child);

        let (rows, _) = resolve_bluetooth_topology_readings(&topology, |_| None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "bt:112233445566");
        assert_eq!(rows[0].name, "Studio Headset Pro");
        assert_eq!(rows[0].level_percent(), 74);
        assert_eq!(rows[0].device_kind, WirelessDeviceKind::Headphones);
        assert!(rows[0].is_connected);
    }

    #[test]
    fn aep_container_battery_and_ble_appearance_classify_wireless_mouse() {
        let cid = "22222222-3333-4444-5555-666666666666";
        let mut topology = BtTopology::default();
        merge_aep_into_topology(
            &mut topology,
            vec![
                AepDeviceRecord {
                    id: "BluetoothLE#BluetoothLE001122334455-aa:bb:cc:dd:ee:ff".to_owned(),
                    name: "UltraLight 8K".to_owned(),
                    container: Some(cid.to_owned()),
                    address: Some(0xAABB_CCDDEEFF),
                    connected: Some(true),
                    battery: None,
                    charging: false,
                    cod_parts: None,
                    ble_appearance: Some(962), // HID Mouse (category 15, subcategory 2)
                    is_container_object: false,
                },
                AepDeviceRecord {
                    id: format!("{{{cid}}}"),
                    name: "UltraLight 8K".to_owned(),
                    container: Some(cid.to_owned()),
                    address: None,
                    connected: None,
                    battery: Some(63),
                    charging: true,
                    cod_parts: None,
                    ble_appearance: None,
                    is_container_object: true,
                },
            ],
        );

        let (rows, _) = resolve_bluetooth_topology_readings(&topology, |_| None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "bt:AABBCCDDEEFF");
        assert_eq!(rows[0].name, "UltraLight 8K");
        assert_eq!(rows[0].level_percent(), 63);
        assert!(rows[0].is_charging);
        assert_eq!(rows[0].device_kind, WirelessDeviceKind::Mouse);
    }

    #[test]
    fn disconnected_container_object_never_emits_reading() {
        let cid = "99999999-8888-7777-6666-555555555555";
        let mut topology = BtTopology::default();
        topology.container_connected.insert(cid.to_owned(), false);
        topology
            .container_address
            .insert(cid.to_owned(), 0xDEAD_BEEF_CAFE);
        merge_aep_into_topology(
            &mut topology,
            vec![AepDeviceRecord {
                id: format!("{{{cid}}}"),
                name: "Sleeping Headset".to_owned(),
                container: Some(cid.to_owned()),
                address: None,
                connected: None,
                battery: Some(50),
                charging: false,
                cod_parts: None,
                ble_appearance: None,
                is_container_object: true,
            }],
        );
        let (rows, _) = resolve_bluetooth_topology_readings(&topology, |_| None);
        assert_eq!(rows.len(), 0);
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
    fn battery_plus_charging_property_decodes_charge_and_rejects_unknown() {
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[0]),
            Some((0, false))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[85]),
            Some((85, false))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[100]),
            Some((100, false))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[101]),
            Some((1, true))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[180]),
            Some((80, true))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_UINT32, &[200, 0, 0, 0]),
            Some((100, true))
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[201]),
            None
        );
        assert_eq!(
            parse_battery_plus_charging_property(DEVPROP_TYPE_BYTE, &[255]),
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

    #[test]
    fn gatt_battery_level_and_multi_characteristic_merge() {
        assert_eq!(parse_gatt_battery_level(&[0]), Some(0));
        assert_eq!(parse_gatt_battery_level(&[100]), Some(100));
        assert_eq!(parse_gatt_battery_level(&[101]), None);
        assert_eq!(parse_gatt_battery_level(&[]), None);
        assert_eq!(parse_gatt_battery_level(&[50, 1]), None);

        let samples = vec![
            BleBatterySample {
                service_handle: 0x0020,
                char_handle: 0x0025,
                level: 72,
                label_hint: Some("Right".to_owned()),
            },
            BleBatterySample {
                service_handle: 0x0020,
                char_handle: 0x0022,
                level: 81,
                label_hint: Some("Left".to_owned()),
            },
            // Duplicate handle updates the earlier value instead of creating a third row.
            BleBatterySample {
                service_handle: 0x0020,
                char_handle: 0x0022,
                level: 84,
                label_hint: None,
            },
            // Out-of-range value is rejected.
            BleBatterySample {
                service_handle: 0x0030,
                char_handle: 0x0032,
                level: 105,
                label_hint: None,
            },
        ];
        let rows = build_ble_gatt_readings(
            "bt:AABBCCDDEEFF",
            "Split Audio",
            WirelessDeviceKind::Headphones,
            samples,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "bt:AABBCCDDEEFF");
        assert_eq!(rows[0].name, "Split Audio (Left)");
        assert_eq!(rows[0].level_percent(), 84);
        assert_eq!(rows[1].id, "bt:AABBCCDDEEFF#2");
        assert_eq!(rows[1].name, "Split Audio (Right)");
        assert_eq!(rows[1].level_percent(), 72);
    }

    #[test]
    fn bluetooth_change_pending_flag_resets_after_read() {
        let _ = take_bluetooth_change_pending();
        assert!(!take_bluetooth_change_pending());
        mark_bluetooth_change_pending_for_test();
        assert!(take_bluetooth_change_pending());
        assert!(!take_bluetooth_change_pending());
    }
}
