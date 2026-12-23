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

/// Maps a WLAN AutoConfig signal quality percentage (`0..=100`) to `0..=5` bars.
#[must_use]
const fn wifi_signal_bars_from_quality(quality: u32) -> u8 {
    let clamped = if quality > 100 { 100 } else { quality };
    clamped.div_ceil(20) as u8
}

/// Maps a Win32 `DOT11_AUTH_ALGORITHM` value into a [`WifiSecurity`].
#[must_use]
const fn wifi_security_from_dot11_auth(
    auth: windows_sys::Win32::NetworkManagement::WiFi::DOT11_AUTH_ALGORITHM,
) -> WifiSecurity {
    use windows_sys::Win32::NetworkManagement::WiFi::{
        DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_OWE, DOT11_AUTH_ALGO_RSNA,
        DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA, DOT11_AUTH_ALGO_WPA_NONE,
        DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT,
        DOT11_AUTH_ALGO_WPA3_SAE,
    };
    match auth {
        DOT11_AUTH_ALGO_80211_OPEN => WifiSecurity::Open,
        DOT11_AUTH_ALGO_WPA | DOT11_AUTH_ALGO_WPA_PSK | DOT11_AUTH_ALGO_WPA_NONE => {
            WifiSecurity::Wpa
        }
        DOT11_AUTH_ALGO_RSNA | DOT11_AUTH_ALGO_RSNA_PSK => WifiSecurity::Wpa2,
        // `DOT11_AUTH_ALGO_WPA3_ENT_192` shares value 8 with `DOT11_AUTH_ALGO_WPA3`.
        DOT11_AUTH_ALGO_WPA3
        | DOT11_AUTH_ALGO_WPA3_SAE
        | DOT11_AUTH_ALGO_OWE
        | DOT11_AUTH_ALGO_WPA3_ENT => WifiSecurity::Wpa3,
        _ => WifiSecurity::Secured,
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

fn sort_wifi_networks(rows: &mut [WifiNetwork]) {
    rows.sort_by(|a, b| {
        b.signal_bars
            .cmp(&a.signal_bars)
            .then_with(|| a.hidden.cmp(&b.hidden))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
}

struct WlanHandle(windows_sys::Win32::Foundation::HANDLE);

impl Drop for WlanHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a live handle opened by `WlanOpenHandle`.
        unsafe {
            windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(self.0, std::ptr::null());
        }
    }
}

struct WlanMemory<T>(*mut T);

impl<T> Drop for WlanMemory<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by a `Wlan*` API and is freed once.
            unsafe {
                windows_sys::Win32::NetworkManagement::WiFi::WlanFreeMemory(self.0.cast());
            }
        }
    }
}

/// Fallback Wi-Fi enumeration via Win32 `wlanapi.dll` for unpackaged Windows 11
/// sessions where WinRT `WiFiAdapter` reports `Unavailable` or an empty list.
fn scan_wifi_wlanapi() -> Vec<WifiNetwork> {
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::NetworkManagement::WiFi::{
        WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED,
        WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_MANUAL_HIDDEN_PROFILES, WLAN_AVAILABLE_NETWORK_LIST,
        WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WlanEnumInterfaces,
        WlanGetAvailableNetworkList, WlanOpenHandle,
    };

    let mut negotiated_version: u32 = 0;
    let mut raw_handle: HANDLE = std::ptr::null_mut();
    // SAFETY: out pointers are valid and properly aligned; handle is owned by `WlanHandle`.
    let status = unsafe {
        WlanOpenHandle(
            2,
            std::ptr::null(),
            &raw mut negotiated_version,
            &raw mut raw_handle,
        )
    };
    if status != ERROR_SUCCESS || raw_handle.is_null() {
        // WlanOpenHandle documents a null handle on failure, but close a
        // non-null handle anyway so a contract-violating callee cannot leak it.
        if !raw_handle.is_null() {
            // SAFETY: `raw_handle` was returned by `WlanOpenHandle` and is not
            // owned anywhere else yet.
            unsafe {
                windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(
                    raw_handle,
                    std::ptr::null(),
                );
            }
        }
        return Vec::new();
    }
    let handle = WlanHandle(raw_handle);

    let mut raw_ifaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    // SAFETY: `handle.0` is live; returned buffer is freed by `WlanMemory`.
    let status = unsafe { WlanEnumInterfaces(handle.0, std::ptr::null(), &raw mut raw_ifaces) };
    if status != ERROR_SUCCESS || raw_ifaces.is_null() {
        return Vec::new();
    }
    let ifaces = WlanMemory(raw_ifaces);

    // SAFETY: `ifaces.0` is non-null and initialized by `WlanEnumInterfaces`;
    // `InterfaceInfo` is a flexible array of `dwNumberOfItems` elements.
    let iface_slice = unsafe {
        let count = (*ifaces.0).dwNumberOfItems as usize;
        if count == 0 || count > isize::MAX as usize / size_of::<WLAN_INTERFACE_INFO>() {
            return Vec::new();
        }
        let first = (&raw const (*ifaces.0).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
        std::slice::from_raw_parts(first, count)
    };

    let mut rows: Vec<WifiNetwork> = Vec::new();
    let mut ssid_index: HashMap<String, usize> = HashMap::new();
    let mut saw_hidden = false;

    for iface in iface_slice {
        let mut raw_list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        // SAFETY: `handle.0` and `iface.InterfaceGuid` are valid; buffer freed by `WlanMemory`.
        let status = unsafe {
            WlanGetAvailableNetworkList(
                handle.0,
                &raw const iface.InterfaceGuid,
                WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_MANUAL_HIDDEN_PROFILES,
                std::ptr::null(),
                &raw mut raw_list,
            )
        };
        if status != ERROR_SUCCESS || raw_list.is_null() {
            continue;
        }
        let list = WlanMemory(raw_list);
        // SAFETY: `list.0` is non-null and initialized by `WlanGetAvailableNetworkList`;
        // `Network` is a flexible array of `dwNumberOfItems` elements.
        let networks = unsafe {
            let count = (*list.0).dwNumberOfItems as usize;
            if count == 0 || count > isize::MAX as usize / size_of::<WLAN_AVAILABLE_NETWORK>() {
                continue;
            }
            let first = (&raw const (*list.0).Network).cast::<WLAN_AVAILABLE_NETWORK>();
            std::slice::from_raw_parts(first, count)
        };

        for network in networks {
            let ssid_len =
                (network.dot11Ssid.uSSIDLength as usize).min(network.dot11Ssid.ucSSID.len());
            let ssid = String::from_utf8_lossy(&network.dot11Ssid.ucSSID[..ssid_len]).into_owned();
            let hidden = ssid.trim().is_empty();
            let signal_bars = wifi_signal_bars_from_quality(network.wlanSignalQuality);
            let security = wifi_security_from_dot11_auth(network.dot11DefaultAuthAlgorithm);
            let secured = network.bSecurityEnabled != 0 || security != WifiSecurity::Open;
            let connected = (network.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0;

            if hidden {
                if saw_hidden {
                    continue;
                }
                saw_hidden = true;
                rows.push(WifiNetwork {
                    ssid,
                    signal_bars,
                    secured,
                    connected,
                    hidden: true,
                    band: None,
                    security,
                });
                continue;
            }

            if let Some(&idx) = ssid_index.get(&ssid) {
                let existing = &mut rows[idx];
                existing.connected |= connected;
                existing.signal_bars = existing.signal_bars.max(signal_bars);
                continue;
            }

            let idx = rows.len();
            ssid_index.insert(ssid.clone(), idx);
            rows.push(WifiNetwork {
                ssid,
                signal_bars,
                secured,
                connected,
                hidden: false,
                band: None,
                security,
            });
        }
    }

    sort_wifi_networks(&mut rows);
    rows
}

fn scan_wifi_winrt() -> WifiScan {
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
    sort_wifi_networks(&mut rows);
    WifiScan {
        access: WifiAccess::Allowed,
        networks: rows,
    }
}

/// Scans every available Wi-Fi network once. Hidden networks (empty SSID)
/// are kept as `hidden` rows, keyed by BSSID so distinct hidden APs do not
/// collapse into one entry.
#[must_use]
pub fn scan_wifi() -> WifiScan {
    let winrt = scan_wifi_winrt();
    if winrt.access == WifiAccess::Denied || !winrt.networks.is_empty() {
        return winrt;
    }
    let fallback = scan_wifi_wlanapi();
    if !fallback.is_empty() {
        return WifiScan {
            access: WifiAccess::Allowed,
            networks: fallback,
        };
    }
    winrt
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
    use crate::wireless_battery::{DevPropKey, Guid, SetupDiGetDevicePropertyW, SpDevinfoData};
    // DEVPKEY_Device_IsConnected = { 83da6326-97a6-4088-9453-a1923f573b29 }, 15.
    let key = DevPropKey {
        fmtid: Guid {
            data1: 0x83da_6326,
            data2: 0x97a6,
            data3: 0x4088,
            data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
        },
        pid: 15,
    };
    let devinfo = SpDevinfoData {
        cb_size: data.cbSize,
        class_guid: Guid {
            data1: data.ClassGuid.data1,
            data2: data.ClassGuid.data2,
            data3: data.ClassGuid.data3,
            data4: data.ClassGuid.data4,
        },
        dev_inst: data.DevInst,
        reserved: data.Reserved,
    };
    let mut prop_type: u32 = 0;
    let mut buf = [0u8; 1];
    let mut required: u32 = 0;
    // SAFETY: `set` and `devinfo` mirror the live SetupAPI handles; `buf` is a
    // 1-byte out buffer large enough for a boolean property value.
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            &raw const devinfo,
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

    #[test]
    fn wifi_signal_quality_maps_to_bars() {
        assert_eq!(wifi_signal_bars_from_quality(0), 0);
        assert_eq!(wifi_signal_bars_from_quality(1), 1);
        assert_eq!(wifi_signal_bars_from_quality(20), 1);
        assert_eq!(wifi_signal_bars_from_quality(21), 2);
        assert_eq!(wifi_signal_bars_from_quality(40), 2);
        assert_eq!(wifi_signal_bars_from_quality(41), 3);
        assert_eq!(wifi_signal_bars_from_quality(60), 3);
        assert_eq!(wifi_signal_bars_from_quality(61), 4);
        assert_eq!(wifi_signal_bars_from_quality(80), 4);
        assert_eq!(wifi_signal_bars_from_quality(81), 5);
        assert_eq!(wifi_signal_bars_from_quality(100), 5);
        assert_eq!(wifi_signal_bars_from_quality(250), 5);
    }

    #[test]
    fn wifi_dot11_auth_maps_to_security() {
        use windows_sys::Win32::NetworkManagement::WiFi::{
            DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_80211_SHARED_KEY, DOT11_AUTH_ALGO_OWE,
            DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA,
            DOT11_AUTH_ALGO_WPA_NONE, DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_WPA3,
            DOT11_AUTH_ALGO_WPA3_ENT, DOT11_AUTH_ALGO_WPA3_ENT_192, DOT11_AUTH_ALGO_WPA3_SAE,
        };
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_80211_OPEN),
            WifiSecurity::Open
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA),
            WifiSecurity::Wpa
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA_PSK),
            WifiSecurity::Wpa
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA_NONE),
            WifiSecurity::Wpa
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_RSNA),
            WifiSecurity::Wpa2
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_RSNA_PSK),
            WifiSecurity::Wpa2
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA3),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA3_ENT_192),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA3_SAE),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_OWE),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_WPA3_ENT),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            wifi_security_from_dot11_auth(DOT11_AUTH_ALGO_80211_SHARED_KEY),
            WifiSecurity::Secured
        );
    }
}
