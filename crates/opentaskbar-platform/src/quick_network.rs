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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_bars: u8,
    pub secured: bool,
    pub connected: bool,
    /// True for a broadcast-hidden network (empty SSID). The picker shows it
    /// as a localized "hidden network" row instead of dropping it, matching
    /// what `netsh wlan show networks` reports.
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothPeer {
    pub name: String,
    /// PnP instance id (`BTHENUM\DEV_<MAC12>\...`, `BTHLE\DEV_<MAC12>\...`). Carries the
    /// stable MAC identity so consumers can match battery rows by `bt:<MAC12>` instead
    /// of by friendly name.
    pub instance_id: String,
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
                let secured = network
                    .SecuritySettings()
                    .and_then(|settings| settings.NetworkAuthenticationType())
                    != Ok(NetworkAuthenticationType::Open80211);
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
            rows.push(BluetoothPeer { name, instance_id });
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
}
