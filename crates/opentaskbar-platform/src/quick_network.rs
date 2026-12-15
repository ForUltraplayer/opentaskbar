//! Bounded WinRT bridge for the Quick Settings Wi-Fi/Bluetooth picker.
//!
//! Scanning and enumeration run on a caller-owned worker. Every async operation is
//! polled with a deadline so a hung adapter or Bluetooth stack can never block the
//! dock UI thread.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows::Devices::WiFi::{
    WiFiAccessStatus, WiFiAdapter, WiFiAvailableNetwork, WiFiConnectionStatus, WiFiReconnectionKind,
};
use windows::Networking::Connectivity::{NetworkAuthenticationType, NetworkInformation};
use windows::Security::Credentials::PasswordCredential;
use windows::core::RuntimeType;
use windows_future::{AsyncStatus, IAsyncAction, IAsyncOperation};

use crate::com::ComApartment;

const WIFI_TIMEOUT: Duration = Duration::from_secs(6);
const BLUETOOTH_TIMEOUT: Duration = Duration::from_secs(4);
const POLL: Duration = Duration::from_millis(8);

/// Radio band a Wi-Fi network advertises, derived from its center frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiBand {
    Band2_4Ghz,
    Band5Ghz,
    Band6Ghz,
}

impl WifiBand {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Band2_4Ghz => "2.4 GHz",
            Self::Band5Ghz => "5 GHz",
            Self::Band6Ghz => "6 GHz",
        }
    }
}

/// Maps a Wi-Fi center frequency in kilohertz to its radio band.
#[must_use]
pub const fn wifi_band_from_khz(freq_khz: i32) -> Option<WifiBand> {
    match freq_khz {
        2_400_000..=2_500_000 => Some(WifiBand::Band2_4Ghz),
        4_900_000..5_925_000 => Some(WifiBand::Band5Ghz),
        5_925_000..=7_200_000 => Some(WifiBand::Band6Ghz),
        _ => None,
    }
}

/// Coarse security classification shown as a short badge in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    Wpa,
    Wpa2,
    Wpa3,
    Secured,
}

impl WifiSecurity {
    #[must_use]
    pub const fn short_label(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::Wpa => Some("WPA"),
            Self::Wpa2 => Some("WPA2"),
            Self::Wpa3 => Some("WPA3"),
            Self::Secured => Some("WPA2"),
        }
    }
}

/// Collapses the detailed WinRT authentication type into a [`WifiSecurity`].
///
/// `Wpa3` and `Wpa3Enterprise192Bits` share the value `10` in the WinRT enum, so
/// only `Wpa3` is matched to avoid an unreachable arm.
fn wifi_security_from_auth(auth: NetworkAuthenticationType) -> WifiSecurity {
    match auth {
        NetworkAuthenticationType::Open80211 => WifiSecurity::Open,
        NetworkAuthenticationType::Wpa | NetworkAuthenticationType::WpaPsk => WifiSecurity::Wpa,
        NetworkAuthenticationType::Rsna | NetworkAuthenticationType::RsnaPsk => WifiSecurity::Wpa2,
        NetworkAuthenticationType::Wpa3
        | NetworkAuthenticationType::Wpa3Sae
        | NetworkAuthenticationType::Wpa3Enterprise => WifiSecurity::Wpa3,
        _ => WifiSecurity::Secured,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_bars: u8,
    pub secured: bool,
    pub connected: bool,
    /// True for a broadcast-hidden network (empty SSID). The picker shows it
    /// as a localized "hidden network" row instead of dropping it, matching
    /// what a saved-profile scan reports.
    pub hidden: bool,
    /// Radio band from the center frequency, when the driver reports one.
    pub band: Option<WifiBand>,
    /// Coarse security class from the network authentication type.
    pub security: WifiSecurity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothPeer {
    pub name: String,
    /// PnP instance id (`BTHENUM\DEV_<MAC12>\...`, `BTHLE\DEV_<MAC12>\...`). Carries the
    /// stable MAC identity so consumers can match battery rows by `bt:<MAC12>` instead
    /// of by friendly name.
    pub instance_id: String,
    /// Whether the device currently reports `DEVPKEY_Device_IsConnected`.
    pub connected: bool,
}

/// Dedupe identity for one enumerated peer: the canonical Bluetooth MAC when the
/// instance id carries one, else the normalized instance id, and only the lowercase
/// name as a last resort. Two distinct devices sharing a friendly name therefore
/// stay separate rows.
fn bluetooth_peer_dedupe_key(instance_id: &str, name: &str) -> String {
    if let Some(bt_id) = crate::wireless_battery::bt_id_from_instance(instance_id) {
        return bt_id.to_ascii_lowercase();
    }
    let instance = instance_id.trim();
    if !instance.is_empty() {
        return format!("instance:{}", instance.to_ascii_lowercase());
    }
    format!("name:{}", name.trim().to_ascii_lowercase())
}

/// Result of the WinRT Wi-Fi access request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiAccess {
    /// The app may scan for nearby networks.
    Allowed,
    /// Windows location/Wi-Fi access consent is denied, so SSIDs are hidden.
    Denied,
    /// No adapter, or the access request could not complete.
    Unavailable,
}

/// One Wi-Fi scan together with the access decision that produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiScan {
    pub access: WifiAccess,
    pub networks: Vec<WifiNetwork>,
}

/// Balanced MTA apartment for one public call. The guard is held for the whole
/// function body so every early return drops it exactly once; when the thread
/// was already in an apartment (`RPC_E_CHANGED_MODE`) the guard owns nothing
/// and dropping it is a no-op, leaving the caller's apartment untouched.
fn com_apartment() -> Option<ComApartment> {
    ComApartment::mta()
}

fn wait_operation<T: RuntimeType + 'static>(
    operation: IAsyncOperation<T>,
    timeout: Duration,
) -> Option<T> {
    let deadline = Instant::now() + timeout;
    while operation.Status().ok()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return None;
        }
        std::thread::sleep(POLL);
    }
    operation.GetResults().ok()
}

fn wait_action(operation: IAsyncAction, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while operation.Status().ok() == Some(AsyncStatus::Started) {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return false;
        }
        std::thread::sleep(POLL);
    }
    operation.GetResults().is_ok()
}

fn wifi_adapters() -> Result<Vec<WiFiAdapter>, WifiAccess> {
    let Some(operation) = WiFiAdapter::RequestAccessAsync().ok() else {
        return Err(WifiAccess::Unavailable);
    };
    let Some(access) = wait_operation(operation, BLUETOOTH_TIMEOUT) else {
        return Err(WifiAccess::Unavailable);
    };
    if access != WiFiAccessStatus::Allowed {
        return Err(WifiAccess::Denied);
    }
    let Some(operation) = WiFiAdapter::FindAllAdaptersAsync().ok() else {
        return Err(WifiAccess::Unavailable);
    };
    let Some(adapters) = wait_operation(operation, BLUETOOTH_TIMEOUT) else {
        return Err(WifiAccess::Unavailable);
    };
    // Enumeration order is not guaranteed: the first entry is often a Wi-Fi
    // Direct virtual adapter whose report stays empty, so callers scan every
    // adapter and merge the results.
    let adapters: Vec<WiFiAdapter> = adapters.into_iter().collect();
    if adapters.is_empty() {
        return Err(WifiAccess::Unavailable);
    }
    Ok(adapters)
}

/// SSID of the profile Windows is currently connected to, if any.
fn connected_ssid() -> Option<String> {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let details = profile.WlanConnectionProfileDetails().ok()?;
    let ssid = details.GetConnectedSsid().ok()?.to_string();
    (!ssid.trim().is_empty()).then_some(ssid)
}

fn collect_available_networks(adapter: &WiFiAdapter) -> Vec<WiFiAvailableNetwork> {
    let Ok(report) = adapter.NetworkReport() else {
        return Vec::new();
    };
    let Ok(networks) = report.AvailableNetworks() else {
        return Vec::new();
    };
    networks.into_iter().collect()
}

/// Fresh scan results can lag the ScanAsync completion signal on some
/// adapters (the first report after a cold start is often empty), so poll
/// briefly until networks appear.
fn wait_for_available_networks(adapter: &WiFiAdapter) -> Vec<WiFiAvailableNetwork> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let networks = collect_available_networks(adapter);
        if !networks.is_empty() || Instant::now() >= deadline {
            return networks;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Scans every available Wi-Fi network once. Hidden networks (empty SSID)
/// are kept as `hidden` rows, keyed by BSSID so distinct hidden APs do not
/// collapse into one entry.
#[must_use]
pub fn scan_wifi() -> WifiScan {
    let Some(_com) = com_apartment() else {
        return WifiScan {
            access: WifiAccess::Unavailable,
            networks: Vec::new(),
        };
    };
    let adapters = match wifi_adapters() {
        Ok(adapters) => adapters,
        Err(access) => {
            return WifiScan {
                access,
                networks: Vec::new(),
            };
        }
    };
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let connected_ssid = connected_ssid();
    for adapter in &adapters {
        // The first scan after radio power-on often returns only a partial
        // result set (driver cache still warming); repeat while the list is
        // still growing, bounded at three scans per adapter.
        for _cycle in 0..3 {
            let before = rows.len();
            if let Ok(scan) = adapter.ScanAsync() {
                let _ = wait_action(scan, WIFI_TIMEOUT);
            }
            let networks = wait_for_available_networks(adapter);
            for network in networks {
                let Ok(ssid) = network.Ssid() else {
                    continue;
                };
                let ssid = ssid.to_string();
                let hidden = ssid.trim().is_empty();
                // Distinct hidden APs share the empty SSID; key them by BSSID
                // so each visible radio still gets its own row.
                let dedupe_key = if hidden {
                    match network.Bssid() {
                        Ok(bssid) if !bssid.to_string().trim().is_empty() => {
                            format!("bssid:{bssid}")
                        }
                        _ => continue,
                    }
                } else {
                    format!("ssid:{ssid}")
                };
                if !seen.insert(dedupe_key) {
                    continue;
                }
                let signal_bars = network.SignalBars().unwrap_or(0).min(5);
                let auth = network
                    .SecuritySettings()
                    .and_then(|settings| settings.NetworkAuthenticationType())
                    .unwrap_or(NetworkAuthenticationType::Unknown);
                let security = wifi_security_from_auth(auth);
                let secured = auth != NetworkAuthenticationType::Open80211;
                let band = network
                    .ChannelCenterFrequencyInKilohertz()
                    .ok()
                    .and_then(wifi_band_from_khz);
                let connected = !hidden
                    && connected_ssid
                        .as_deref()
                        .is_some_and(|current| current == ssid);
                rows.push(WifiNetwork {
                    ssid,
                    signal_bars,
                    secured,
                    connected,
                    hidden,
                    band,
                    security,
                });
            }
            if rows.len() == before {
                break;
            }
        }
    }
    rows.sort_by(|a, b| {
        b.signal_bars
            .cmp(&a.signal_bars)
            .then_with(|| a.hidden.cmp(&b.hidden))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    WifiScan {
        access: WifiAccess::Allowed,
        networks: rows,
    }
}

/// Attempts to join one visible network, supplying `password` through
/// `ConnectWithPasswordCredentialAsync` for secured networks.
#[must_use]
pub fn connect_wifi_with_password(ssid: &str, password: Option<&str>) -> bool {
    let Some(_com) = com_apartment() else {
        return false;
    };
    let credential = match password {
        Some(password) if !password.is_empty() => {
            let ssid_h = windows::core::HSTRING::from(ssid);
            let empty = windows::core::HSTRING::from("");
            let password_h = windows::core::HSTRING::from(password);
            match PasswordCredential::CreatePasswordCredential(&ssid_h, &empty, &password_h) {
                Ok(credential) => Some(credential),
                Err(_) => return false,
            }
        }
        _ => None,
    };
    let Ok(adapters) = wifi_adapters() else {
        return false;
    };
    for adapter in &adapters {
        // Cold scans can miss the target SSID; one retry covers the warm-up.
        for _cycle in 0..2 {
            if let Ok(scan) = adapter.ScanAsync() {
                let _ = wait_action(scan, WIFI_TIMEOUT);
            }
            let networks = wait_for_available_networks(adapter);
            for network in networks {
                if network.Ssid().is_ok_and(|value| value == ssid) {
                    let operation = match &credential {
                        Some(credential) => adapter.ConnectWithPasswordCredentialAsync(
                            &network,
                            WiFiReconnectionKind::Automatic,
                            credential,
                        ),
                        None => adapter.ConnectAsync(&network, WiFiReconnectionKind::Automatic),
                    };
                    let Ok(operation) = operation else {
                        return false;
                    };
                    let Some(result) = wait_operation(operation, WIFI_TIMEOUT) else {
                        return false;
                    };
                    return result
                        .ConnectionStatus()
                        .is_ok_and(|status| status == WiFiConnectionStatus::Success);
                }
            }
        }
    }
    false
}

/// Joins a broadcast-hidden network by its real SSID + password, using the
/// first empty-SSID scan entry as the connection target.
#[must_use]
pub fn connect_wifi_hidden(ssid: &str, password: &str) -> bool {
    if ssid.is_empty() || password.is_empty() {
        return false;
    }
    let Some(_com) = com_apartment() else {
        return false;
    };
    let ssid_h = windows::core::HSTRING::from(ssid);
    let empty = windows::core::HSTRING::from("");
    let password_h = windows::core::HSTRING::from(password);
    let Ok(credential) = PasswordCredential::CreatePasswordCredential(&ssid_h, &empty, &password_h)
    else {
        return false;
    };
    let Ok(adapters) = wifi_adapters() else {
        return false;
    };
    for adapter in &adapters {
        for _cycle in 0..2 {
            if let Ok(scan) = adapter.ScanAsync() {
                let _ = wait_action(scan, WIFI_TIMEOUT);
            }
            let networks = wait_for_available_networks(adapter);
            for network in networks {
                let is_hidden = network
                    .Ssid()
                    .is_ok_and(|value| value.to_string().trim().is_empty());
                if is_hidden {
                    let Ok(operation) = adapter.ConnectWithPasswordCredentialAndSsidAsync(
                        &network,
                        WiFiReconnectionKind::Automatic,
                        &credential,
                        &ssid_h,
                    ) else {
                        return false;
                    };
                    let Some(result) = wait_operation(operation, WIFI_TIMEOUT) else {
                        return false;
                    };
                    return result
                        .ConnectionStatus()
                        .is_ok_and(|status| status == WiFiConnectionStatus::Success);
                }
            }
        }
    }
    false
}

/// Disconnects every Wi-Fi adapter from its current network.
///
/// Returns `true` when at least one adapter disconnected successfully.
#[must_use]
pub fn disconnect_wifi() -> bool {
    let Some(_com) = com_apartment() else {
        return false;
    };
    let Ok(adapters) = wifi_adapters() else {
        return false;
    };
    let mut disconnected = false;
    for adapter in &adapters {
        if adapter.Disconnect().is_ok() {
            disconnected = true;
        }
    }
    disconnected
}

/// Device property key struct for `SetupDiGetDevicePropertyW`.
#[repr(C)]
struct DevPropKey {
    fmtid: windows_sys::core::GUID,
    pid: u32,
}

#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiGetDevicePropertyW(
        device_info_set: isize,
        device_info_data: *const windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
        flags: u32,
    ) -> i32;
}

/// `DEVPROP_TYPE_BOOLEAN` discriminator value.
const DEVPROP_TYPE_BOOLEAN: u32 = 17;

/// Reads `DEVPKEY_Device_IsConnected` for one device node synchronously.
///
/// Defaults to `false` on any error (missing property, unsupported type, or
/// a failed call), so a scan never treats an unreadable device as connected.
fn device_is_connected(
    set: isize,
    data: &windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
) -> bool {
    // DEVPKEY_Device_IsConnected = { 83da6326-97a6-4088-9453-a1923f573b29 }, 15.
    let key = DevPropKey {
        fmtid: windows_sys::core::GUID {
            data1: 0x83da_6326,
            data2: 0x97a6,
            data3: 0x4088,
            data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
        },
        pid: 15,
    };
    let mut prop_type: u32 = 0;
    let mut buf = [0u8; 1];
    let mut required: u32 = 0;
    // SAFETY: `set` and `data` are live handles from SetupAPI; `buf` is a
    // 1-byte out buffer large enough for a boolean property value.
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            data,
            &raw const key,
            &raw mut prop_type,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &raw mut required,
            0,
        )
    };
    ok != 0 && prop_type == DEVPROP_TYPE_BOOLEAN && buf[0] != 0
}

/// Enumerates paired Bluetooth devices (classic and LE) without connecting.
///
/// Uses SetupAPI over the Bluetooth device class instead of WinRT
/// DeviceInformation: on current Windows the AQS-filter enumeration can hang
/// indefinitely in the async status query (observed live), which would wedge
/// the scan thread. The classic BluetoothFindFirstDevice registry walk has
/// the opposite blind spot (BLE-only devices such as Xbox controllers and
/// gaming mice never appear in it), so SetupAPI device-instance enumeration
/// is the single source that covers both transports.
#[must_use]
pub fn bluetooth_peers() -> Vec<BluetoothPeer> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_PRESENT, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
        SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceRegistryPropertyW,
    };
    use windows_sys::Win32::Foundation::HWND;

    // GUID_DEVCLASS_BLUETOOTH (devguid.h).
    let guid_devclass_bluetooth: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0xe0cb_f06c_cd8b_4647_bb8a_263b_43f0_f974);
    // SPDRP_FRIENDLY_NAME.
    const SPDRP_FRIENDLY_NAME: u32 = 12;

    // SAFETY: null enumerator/parent enumerates the whole class; handle owned below.
    let set = unsafe {
        SetupDiGetClassDevsW(
            &raw const guid_devclass_bluetooth,
            std::ptr::null(),
            HWND::default(),
            DIGCF_PRESENT,
        )
    };
    // HDEVINFO is an isize handle; INVALID_HANDLE_VALUE is -1.
    if set == -1 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let mut index: u32 = 0;
    loop {
        // SAFETY: plain-data struct; zeroed is valid before Enum fills it.
        let mut data: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        // SAFETY: `set` is live; `data` is a correctly sized out buffer.
        if unsafe { SetupDiEnumDeviceInfo(set, index, &raw mut data) } == 0 {
            break;
        }
        index += 1;
        let mut instance_buf = [0u16; 512];
        let mut required: u32 = 0;
        // SAFETY: buffer is large enough for typical instance ids; truncation
        // only risks the \DEV_ filter below, never memory safety.
        if unsafe {
            SetupDiGetDeviceInstanceIdW(
                set,
                &raw const data,
                instance_buf.as_mut_ptr(),
                instance_buf.len() as u32,
                &raw mut required,
            )
        } == 0
        {
            continue;
        }
        let instance_id = String::from_utf16_lossy(&instance_buf)
            .trim_end_matches('\0')
            .to_owned();
        // Real paired devices are the \DEV_ nodes; service/profile nodes
        // (BTHLEDEVICE\{...}, BTHENUM\{service-guid}) and enumerators are not.
        if !instance_id.contains("\\DEV_") {
            continue;
        }
        let mut name_buf = [0u16; 512];
        let mut name_len: u32 = 0;
        // SAFETY: u16 buffer; the API writes at most the buffer size in bytes.
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                &raw const data,
                SPDRP_FRIENDLY_NAME,
                std::ptr::null_mut(),
                name_buf.as_mut_ptr().cast(),
                (name_buf.len() * size_of::<u16>()) as u32,
                &raw mut name_len,
            )
        } == 0
        {
            continue;
        }
        let name = String::from_utf16_lossy(&name_buf)
            .trim_end_matches('\0')
            .trim()
            .to_owned();
        if !name.is_empty() && seen.insert(bluetooth_peer_dedupe_key(&instance_id, &name)) {
            let connected = device_is_connected(set, &data);
            rows.push(BluetoothPeer {
                name,
                instance_id,
                connected,
            });
        }
    }
    // SAFETY: `set` came from SetupDiGetClassDevsW above.
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_dedupe_keys_by_mac_identity_before_name() {
        // Same friendly name, distinct MACs: both peers must keep their own row.
        let a = bluetooth_peer_dedupe_key(r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0", "Buds Pro");
        let b = bluetooth_peer_dedupe_key(r"BTHLE\DEV_112233445566\7&1&0", "Buds Pro");
        assert_ne!(a, b);

        // Same MAC, different names / service nodes: one physical device.
        let c = bluetooth_peer_dedupe_key(r"BTHENUM\{0000110B}-...\7&1&0&AABBCCDDEEFF_C", "X");
        assert_eq!(a, c);

        // Embedded-MAC forms canonicalize to the same `bt:<mac12>` key.
        assert_eq!(
            bluetooth_peer_dedupe_key(r"BTHLE\DEV_aabbccddeeff\7&1&0", "Lowercase"),
            a
        );

        // No MAC: fall back to the instance id, then to the lowercase name.
        let no_mac = bluetooth_peer_dedupe_key(r"BTHHFENUM\BthHFPAudio\8&3A2B&0&97", "Buds Pro");
        assert_eq!(no_mac, "instance:bthhfenum\\bthhfpaudio\\8&3a2b&0&97");
        assert_eq!(
            bluetooth_peer_dedupe_key("", "Buds Pro"),
            bluetooth_peer_dedupe_key("  ", "buds pro")
        );
    }

    #[test]
    fn wifi_band_maps_center_frequencies() {
        assert_eq!(wifi_band_from_khz(2_412_000), Some(WifiBand::Band2_4Ghz));
        assert_eq!(wifi_band_from_khz(2_400_000), Some(WifiBand::Band2_4Ghz));
        assert_eq!(wifi_band_from_khz(2_500_000), Some(WifiBand::Band2_4Ghz));
        assert_eq!(wifi_band_from_khz(5_180_000), Some(WifiBand::Band5Ghz));
        assert_eq!(wifi_band_from_khz(4_900_000), Some(WifiBand::Band5Ghz));
        assert_eq!(wifi_band_from_khz(5_924_999), Some(WifiBand::Band5Ghz));
        assert_eq!(wifi_band_from_khz(5_925_000), Some(WifiBand::Band6Ghz));
        assert_eq!(wifi_band_from_khz(6_115_000), Some(WifiBand::Band6Ghz));
        assert_eq!(wifi_band_from_khz(7_200_000), Some(WifiBand::Band6Ghz));
        assert_eq!(wifi_band_from_khz(0), None);
        assert_eq!(wifi_band_from_khz(2_399_999), None);
        assert_eq!(wifi_band_from_khz(7_200_001), None);
    }

    #[test]
    fn wifi_band_labels_are_stable() {
        assert_eq!(WifiBand::Band2_4Ghz.label(), "2.4 GHz");
        assert_eq!(WifiBand::Band5Ghz.label(), "5 GHz");
        assert_eq!(WifiBand::Band6Ghz.label(), "6 GHz");
    }

    #[test]
    fn wifi_security_short_labels() {
        assert_eq!(WifiSecurity::Open.short_label(), None);
        assert_eq!(WifiSecurity::Wpa.short_label(), Some("WPA"));
        assert_eq!(WifiSecurity::Wpa2.short_label(), Some("WPA2"));
        assert_eq!(WifiSecurity::Wpa3.short_label(), Some("WPA3"));
        assert_eq!(WifiSecurity::Secured.short_label(), Some("WPA2"));
    }
}
