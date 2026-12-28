//! Sistem tepsisi keşfi, sabit pin kimliği ve `TaskbarCreated` yayını.
//!
//! Başvurular: `TrayHost.cs`, `TrayIconSource.cs`, `TrayIcons.cs`,
//! `TrayPinIdentity.cs`.
//!
//! Tamamlanan kısım: `HKCU\Control Panel\NotifyIconSettings` altındaki ikon
//! kayıtlarını (GUID alt anahtarı, ExecutablePath, InitialTooltip, UID)
//! okumak, KNOWNFOLDERID biçimindeki `{GUID}\relative\path` yollarını
//! `User Shell Folders` kayıt defterinden çözmek, `%DEĞİŞKEN%` genişletmek,
//! (GUID, path, UID) bazında tekrar ayıklamak ve sabit pin anahtarı üretmek.
//!
//! Pin anahtarları tek bir biçimde kanonikleştirilir: `guid:<D>` veya
//! `path:<küçük yol>`. `DockSettings` eski sürümlerde ham exe yolu (ve bazen
//! `path:<yol>|<uid>` / `shell:AppsFolder\...`) sakladığı için `matches_pin()`
//! bu biçimlerin hepsini kabul eder; yeni pinler de host başlangıcında registry
//! anlık görüntüsü üzerinden çözümlenir.
//!
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(
    clippy::filter_map_next,
    clippy::map_unwrap_or,
    clippy::option_option,
    clippy::redundant_closure_for_method_calls
)]
#![cfg(windows)]

use std::collections::{HashMap, hash_map::Entry};
use std::path::Path;

use opentaskbar_core::i18n as loc;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::PWSTR;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
};
use windows_sys::Win32::UI::Shell::{
    KF_FLAG_DONT_VERIFY, NOTIFYICONIDENTIFIER, SHGetKnownFolderPath, Shell_NotifyIconGetRect,
};
use windows_sys::core::GUID;

const SETTINGS_KEY: &str = r"Control Panel\NotifyIconSettings";
const USER_SHELL_FOLDERS: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";

/// Bir arka plan uygulamasının tepsisindeki ikonu temsil eder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIconInfo {
    /// `pin_key()` ile üretilen sabit kimlik.
    pub key: String,
    /// Tek satırlık, temizlenmiş gösterim adı.
    pub name: String,
    /// Çözümlenmiş, genişletilmiş yürütülebilir dosya yolu.
    pub executable_path: String,
    /// Vista+ kayıt defteri alt anahtarından gelen GUID (D biçimi).
    pub guid: Option<String>,
    /// Aynı exe'den gelen birden fazla ikonu ayıran UID.
    pub uid: Option<u32>,
    /// Windows görev çubuğu bildirim alanında terfi ettirilmiş (`IsPromoted == 1`).
    pub is_promoted: bool,
    /// Last native tray artwork cached by Explorer, if requested and present.
    pub snapshot: Option<crate::icon_cache::RawIcon>,
}

use crate::win32_helpers::wide;

fn open_key(path: &str) -> Option<HKEY> {
    let path = wide(path);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: `path` NUL-terminated; `key` is only used when the call succeeds.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) };
    (status == 0).then_some(key)
}

/// Alt anahtar ve değer sayılarını döndürür (hata durumunda ikisi de 0).
fn key_counts(key: HKEY) -> (u32, u32) {
    let mut subkeys = 0u32;
    let mut values = 0u32;
    // SAFETY: tüm çıkış parametreleri isteğe bağlı; yalnızca iki sayaç isteniyor.
    let _ = unsafe {
        RegQueryInfoKeyW(
            key,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            &mut subkeys,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut values,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (subkeys, values)
}

/// REG_SZ / REG_EXPAND_SZ değerini okur, EXPAND_SZ ise ortam değişkenlerini açar.
fn read_reg_string(key: HKEY, name: &str) -> Option<String> {
    let name = wide(name);
    let mut value_type = 0u32;
    let mut size = 0u32;
    // SAFETY: ilk çağrı yalnızca boyut/tip sorgular (lpdata = null).
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != 0
        || size == 0
        || !size.is_multiple_of(2)
        || size > 131_072
        || (value_type != REG_SZ && value_type != REG_EXPAND_SZ)
    {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    // SAFETY: `bytes` yeterli boyutta ve çağrı boyunca geçerli.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut value_type,
            bytes.as_mut_ptr(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let words: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
    let raw = String::from_utf16_lossy(&words[..end]);
    Some(if value_type == REG_EXPAND_SZ {
        expand_env(&raw)
    } else {
        raw
    })
}

fn read_reg_u32(key: HKEY, name: &str) -> Option<u32> {
    let name = wide(name);
    let mut value = 0u32;
    let mut value_type = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: DWORD için 4 baytlık geçerli bir hedef gösteriliyor.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut value_type,
            (&mut value as *mut u32).cast::<u8>(),
            &mut size,
        )
    };
    if status != 0 || value_type != REG_DWORD || size != 4 {
        return None;
    }
    Some(value)
}

fn read_icon_snapshot(key: HKEY) -> Option<crate::icon_cache::RawIcon> {
    let name = wide("IconSnapshot");
    let mut kind = 0u32;
    let mut size = 0u32;
    // SAFETY: query the registry value's type and length before allocating.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut kind,
            std::ptr::null_mut(),
            &raw mut size,
        )
    };
    if status != 0 || kind != REG_BINARY || size == 0 || size > 256 * 1024 {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    // SAFETY: the allocated buffer has the length given to RegQueryValueExW.
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut kind,
            bytes.as_mut_ptr(),
            &raw mut size,
        )
    };
    if status != 0 || kind != REG_BINARY {
        return None;
    }
    bytes.truncate(size as usize);
    decode_icon_snapshot(&bytes)
}

fn decode_icon_snapshot(bytes: &[u8]) -> Option<crate::icon_cache::RawIcon> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    // Notification art is small. Bound decode resources even for corrupted registry data.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut pixels = rgba.into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(crate::icon_cache::RawIcon {
        width,
        height,
        pixels: pixels.into(),
    })
}

fn read_uid(key: HKEY) -> Option<u32> {
    for name in ["UID", "uID", "UId"] {
        if let Some(value) = read_reg_u32(key, name) {
            return Some(value);
        }
        if let Some(text) = read_reg_string(key, name)
            && let Ok(value) = text.trim().parse::<u32>()
        {
            return Some(value);
        }
    }
    None
}

fn read_is_promoted(key: HKEY) -> bool {
    read_reg_u32(key, "IsPromoted") == Some(1)
}

/// `%USERPROFILE%` gibi değişkenleri açar; çözülemeyenler korunur.
fn expand_env(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let variable = &after[..end];
                if let Ok(value) = std::env::var(variable) {
                    output.push_str(&value);
                    rest = &after[end + 1..];
                    continue;
                }
                output.push('%');
                rest = after;
            }
            _ => {
                output.push('%');
                rest = after;
            }
        }
    }
    output.push_str(rest);
    output
}

/// `HKCU\...\User Shell Folders` değerlerinden GUID -> yol eşlemesi kurar.
fn known_folders() -> HashMap<String, String> {
    let mut folders = HashMap::new();
    let Some(key) = open_key(USER_SHELL_FOLDERS) else {
        return folders;
    };
    let (_, value_count) = key_counts(key);
    for index in 0..value_count {
        let mut name = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        // SAFETY: sağlanan tampon geçerli; durum kodu kontrol ediliyor.
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 || name_len == 0 {
            continue;
        }
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        if let Some(path) = read_reg_string(key, &name)
            && !path.is_empty()
        {
            folders.insert(name.to_lowercase(), path);
        }
    }
    // SAFETY: `key` bu fonksiyonda bir kez açıldı ve bir kez kapatılır.
    unsafe { RegCloseKey(key) };
    folders
}

fn resolve_known_folder(id: &str) -> Option<String> {
    let id = normalize_guid(id)?;
    let numeric = u128::from_str_radix(&id.replace('-', ""), 16).ok()?;
    let mut path = std::ptr::null_mut();
    // SAFETY: the GUID and output pointer are valid for the call. A null token
    // selects the current user. DONT_VERIFY also allows ACL-restricted folders.
    let result = unsafe {
        SHGetKnownFolderPath(
            &GUID::from_u128(numeric),
            KF_FLAG_DONT_VERIFY as u32,
            std::ptr::null_mut(),
            &mut path,
        )
    };
    let resolved = if result >= 0 && !path.is_null() {
        // SAFETY: a successful call returned an owned NUL-terminated UTF-16 string.
        unsafe { PWSTR(path).to_string() }
            .ok()
            .filter(|p| !p.is_empty())
    } else {
        None
    };
    // SAFETY: the shell allocation gets freed even on failure. Null is allowed.
    unsafe { CoTaskMemFree(Some(path.cast())) };
    resolved.or_else(|| known_folder_env(&id))
}

fn known_folder_env(id: &str) -> Option<String> {
    let (variable, subdir) = match id {
        "6d809377-6af0-444b-8957-a3773f02200e" => ("ProgramW6432", ""),
        "7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e" => ("ProgramFiles(x86)", ""),
        "905e63b6-c1bf-494e-b29c-65b732d3d21a" => ("ProgramFiles", ""),
        "1ac14e77-02e7-4e5d-b744-2eb1ae5198b7" => ("SystemRoot", "System32"),
        "d65231b0-b2f1-4857-a4ce-a8e7c6ea7d27" => ("SystemRoot", "SysWOW64"),
        "f38bf404-1d43-42f2-9305-67de0b28fc23" => ("SystemRoot", ""),
        "62ab5d82-fdc1-4dc3-a9dd-070d1d495d97" => ("ProgramData", ""),
        "f1b32785-6fba-4fcf-9d55-7b8e7f157091" => ("LOCALAPPDATA", ""),
        "3eb685db-65f9-4cf6-a03a-e3ef65729f3d" => ("APPDATA", ""),
        "5e6c858f-0e22-4760-9afe-ea3317b67173" => ("USERPROFILE", ""),
        _ => return None,
    };
    let root = std::env::var(variable)
        .ok()
        .filter(|value| !value.is_empty())?;
    if subdir.is_empty() {
        Some(root)
    } else {
        Some(format!("{}\\{subdir}", root.trim_end_matches('\\')))
    }
}

/// `{KNOWNFOLDERID}\göreli\yol` değerlerini çözümler; düz yolları genişletir.
fn resolve_path(raw: &str, folders: &HashMap<String, String>) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if raw.starts_with('{') {
        let Some(end) = raw.find('}') else {
            return String::new();
        };
        let id = raw[..=end].to_ascii_lowercase();
        let Some(folder) = folders
            .get(&id)
            .cloned()
            .or_else(|| resolve_known_folder(&id))
            .filter(|path| !path.is_empty())
        else {
            return String::new();
        };
        let relative = raw[end + 1..].trim_start_matches(['\\', '/']);
        return if relative.is_empty() {
            folder
        } else {
            format!("{}\\{}", folder.trim_end_matches('\\'), relative)
        };
    }
    expand_env(raw)
}

/// GUID değerini `D` biçimine (8-4-4-4-12, küçük harf) getirir.
fn normalize_guid(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '{' || c == '}');
    let hex: String = trimmed.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 || trimmed.chars().any(|c| !c.is_ascii_hexdigit() && c != '-') {
        return None;
    }
    let hex = hex.to_ascii_lowercase();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// Bounded subkey scan limit for direct GUID ownership checks on the spy thread.
const MAX_GUID_SCAN_SUBKEYS: u32 = 2048;

/// Outcome of verifying a notification icon GUID against `NotifyIconSettings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuidOwnership {
    /// `NotifyIconSettings` records this GUID for the given executable path.
    Confirmed,
    /// Invalid input, no matching entry, or recorded for a different executable path.
    Denied,
    /// `HKCU\Control Panel\NotifyIconSettings` is absent (for example on Windows 10)
    /// or exceeded the bounded scan cap, so ownership cannot be verified from the registry.
    Unavailable,
}

/// Lightweight, bounded check of whether Explorer recorded `guid` for `path`
/// under `HKCU\Control Panel\NotifyIconSettings`, without calling
/// [`enumerate_tray_icons`] or enumerating `User Shell Folders`.
///
/// Windows 10 has no `NotifyIconSettings` key, so this returns
/// [`GuidOwnership::Unavailable`] there rather than fabricating ownership.
pub fn guid_ownership(guid: &str, path: &str) -> GuidOwnership {
    let path = path.trim();
    let Some(guid) = normalize_guid(guid) else {
        return GuidOwnership::Denied;
    };
    if path.is_empty() {
        return GuidOwnership::Denied;
    }
    let Some(root) = open_key(SETTINGS_KEY) else {
        return GuidOwnership::Unavailable;
    };
    // Older layouts may use the GUID directly as the subkey name (with or without braces).
    for subkey in [format!("{{{guid}}}"), guid.clone()] {
        if let Some(child) = open_key(&format!("{SETTINGS_KEY}\\{subkey}")) {
            let raw_path = read_reg_string(child, "ExecutablePath");
            // SAFETY: `child` was opened once above and is closed before continuing.
            unsafe { RegCloseKey(child) };
            if guid_record_ownership(raw_path.as_deref(), path) == GuidOwnership::Confirmed {
                // SAFETY: `root` was opened once above and is closed before returning.
                unsafe { RegCloseKey(root) };
                return GuidOwnership::Confirmed;
            }
        }
    }

    let (subkey_count, _) = key_counts(root);
    let scan_limit = subkey_count.min(MAX_GUID_SCAN_SUBKEYS);
    let mut name = [0u16; 256];
    for index in 0..scan_limit {
        let mut name_len = name.len() as u32;
        // SAFETY: `name` stays valid for the duration of the call and `name_len` is checked.
        let status = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 || name_len == 0 {
            continue;
        }
        let subkey = String::from_utf16_lossy(&name[..name_len as usize]);
        let Some(child) = open_key(&format!("{SETTINGS_KEY}\\{subkey}")) else {
            continue;
        };
        let confirmed = read_reg_string(child, "IconGuid")
            .and_then(|raw| normalize_guid(&raw))
            .is_some_and(|known| known == guid)
            && guid_record_ownership(read_reg_string(child, "ExecutablePath").as_deref(), path)
                == GuidOwnership::Confirmed;
        // SAFETY: `child` was opened once for this loop iteration.
        unsafe { RegCloseKey(child) };
        if confirmed {
            // SAFETY: `root` was opened once above and is closed before returning.
            unsafe { RegCloseKey(root) };
            return GuidOwnership::Confirmed;
        }
    }
    // SAFETY: `root` was opened once above and is closed before returning.
    unsafe { RegCloseKey(root) };
    if subkey_count > scan_limit {
        GuidOwnership::Unavailable
    } else {
        GuidOwnership::Denied
    }
}

fn guid_record_ownership(raw_path: Option<&str>, expected_path: &str) -> GuidOwnership {
    let expected_path = expected_path.trim();
    if expected_path.is_empty() {
        return GuidOwnership::Denied;
    }
    let Some(raw_path) = raw_path.map(str::trim).filter(|p| !p.is_empty()) else {
        return GuidOwnership::Denied;
    };
    let resolved = resolve_path(raw_path, &HashMap::new());
    if !resolved.is_empty() && resolved.eq_ignore_ascii_case(expected_path) {
        GuidOwnership::Confirmed
    } else {
        GuidOwnership::Denied
    }
}

/// Confirms that the Shell still has the notification icon registered.
/// A successful query can also identify an icon in the collapsed overflow.
pub fn notification_icon_exists(hwnd: usize, uid: Option<u32>, guid: Option<&str>) -> bool {
    notification_icon_rect(hwnd, uid, guid).is_some()
}

/// Returns the Shell's rectangle for the registered notification icon.
/// A collapsed overflow can report the chevron instead of the icon itself.
pub fn notification_icon_rect(hwnd: usize, uid: Option<u32>, guid: Option<&str>) -> Option<RECT> {
    let guid = guid
        .and_then(normalize_guid)
        .and_then(|guid| u128::from_str_radix(&guid.replace('-', ""), 16).ok());
    if guid.is_none() && (hwnd == 0 || uid.is_none()) {
        return None;
    }
    let identifier = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd as _,
        uID: uid.unwrap_or_default(),
        guidItem: GUID::from_u128(guid.unwrap_or_default()),
    };
    let mut rect = RECT::default();
    // SAFETY: identifier contains a Shell GUID or HWND/UID; rect is writable.
    // S_FALSE can describe the collapsed overflow, but a success status with
    // an empty rectangle does not identify a registered icon.
    let result = unsafe { Shell_NotifyIconGetRect(&raw const identifier, &raw mut rect) };
    (result >= 0 && rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
}

/// Stable pin key: GUID when available, otherwise executable path and icon ID.
pub fn pin_key(guid: Option<&str>, path: Option<&str>, uid: Option<u32>) -> String {
    if let Some(guid) = guid.and_then(normalize_guid) {
        return format!("guid:{guid}");
    }
    let path = path.unwrap_or("").trim().to_lowercase();
    if path.is_empty() {
        return String::new();
    }
    let key = format!("path:{path}");
    uid.map_or_else(|| key.clone(), |uid| format!("{key}|{uid}"))
}

/// Registry kaydının gerçek bir arka plan uygulaması olup olmadığını söyler.
///
/// Klasör ön eki (System32/SystemApps) *filtrelenmez*: örneğin
/// `SecurityHealthSystray.exe` meşru bir System32 tepsi ikonudur. Yalnızca
/// bilinen yardımcı/altyapı süreçleri ve görünmeyen kayıtlar ayıklanır.
pub fn is_helper_executable(path: &str) -> bool {
    let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
    let file = file.split_once(',').map_or(file, |(name, _)| name.trim());
    const HELPERS: [&str; 27] = [
        "explorer.exe",
        "opentaskbar.exe",
        "opentaskbar-x64.exe",
        "opentaskbar-x86.exe",
        "opentaskbar-arm64.exe",
        "opentaskbar-app.exe",
        "opentaskbarwatchdog.exe",
        "opentaskbar-watchdog.exe",
        "opentaskbarupdater.exe",
        "opentaskbarupdater-old.exe",
        "opentaskbar-netmonitor.exe",
        "applicationframehost.exe",
        "runtimebroker.exe",
        "dllhost.exe",
        "conhost.exe",
        "sihost.exe",
        "ctfmon.exe",
        "taskhostw.exe",
        "searchhost.exe",
        "startmenuexperiencehost.exe",
        "shellexperiencehost.exe",
        "textinputhost.exe",
        "widgets.exe",
        "widgetservice.exe",
        "msedgewebview2.exe",
        "crashpad_handler.exe",
        "rundll32.exe",
    ];
    HELPERS.iter().any(|name| file.eq_ignore_ascii_case(name))
}

/// Ham registry alanlarından (ExecutablePath, InitialTooltip, UID, GUID, IsPromoted)
/// doğrulanmış bir ikon kaydı üretir. Saf yardımcı; okuma/kapatma Win32
/// çağrıları `enumerate_tray_icons()` içinde kalır.
pub(super) fn registry_icon_record(
    raw_path: Option<&str>,
    tooltip: Option<&str>,
    guid: Option<&str>,
    uid: Option<u32>,
    is_promoted: bool,
    folders: &HashMap<String, String>,
) -> Option<TrayIconInfo> {
    let raw_path = raw_path?.trim();
    if raw_path.is_empty() {
        return None;
    }
    let executable_path = resolve_path(raw_path, folders);
    let file_name = Path::new(&executable_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if file_name.is_empty() || is_helper_executable(file_name) {
        return None;
    }
    let guid = guid.and_then(normalize_guid);
    Some(TrayIconInfo {
        key: pin_key(guid.as_deref(), Some(&executable_path), uid),
        name: clean_title(tooltip, &executable_path),
        executable_path,
        guid,
        uid,
        is_promoted,
        snapshot: None,
    })
}

/// Normalize a persistent notification icon identity. Older path-only keys
/// remain path wildcards; explicit UIDs remain distinct.
pub fn canonical_pin_key(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.to_lowercase();
    let raw = lower.as_str();
    if let Some(rest) = raw.strip_prefix("guid:") {
        return normalize_guid(rest)
            .map(|guid| format!("guid:{guid}"))
            .unwrap_or_default();
    }
    if let Some(rest) = raw.strip_prefix("uid:") {
        if let Some(guid) = rest.split('|').filter_map(normalize_guid).next() {
            return format!("guid:{guid}");
        }
        return String::new();
    }
    let path = raw
        .strip_prefix("path:")
        .unwrap_or(raw)
        .split('|')
        .next()
        .unwrap_or_default()
        .trim();
    if path.is_empty() {
        return String::new();
    }
    if path.contains('\\') || path.contains('/') {
        pin_key(None, Some(path), key_uid(raw).flatten())
    } else {
        path.to_ascii_lowercase()
    }
}

/// UID'li eski anahtarların UID'si: `Some(None)` joker (`|*`), `Some(Some(n))`
/// açık UID, `None` anahtarda UID bulunmadığı anlamına gelir.
fn key_uid(raw: &str) -> Option<Option<u32>> {
    let suffix = raw.trim().split('|').nth(1)?;
    if suffix == "*" {
        return Some(None);
    }
    suffix.parse::<u32>().ok().map(Some)
}

/// Bir pin spec'inin (ham yol veya kanonik anahtar) bir exe yoluna işaret edip
/// etmediğini söyler. Flyout satırlarının pin durumunu korur.
pub fn pin_key_matches_path(key: &str, path: &str) -> bool {
    let a = canonical_pin_key(key);
    let b = canonical_pin_key(path);
    !a.is_empty() && !b.is_empty() && a == b
}

/// İki pin anahtarının (ham yol dahil) aynı ikonu temsil edip etmediğini söyler.
pub fn pin_keys_equal(a: &str, b: &str) -> bool {
    let a = canonical_pin_key(a);
    let b = canonical_pin_key(b);
    !a.is_empty() && !b.is_empty() && a == b
}

/// Kayıtlı bir pin anahtarının bu ikona ait olup olmadığını söyler.
///
/// GUID'li bir ikon, registry fallback'inden gelen path anahtarıyla da eşleşir
/// (`TrayPinIdentity.Matches` davranışı); eski UID'li anahtarlar desteklenir.
pub fn matches_pin(info: &TrayIconInfo, key: &str) -> bool {
    let key = key.trim();
    if key.is_empty() {
        return false;
    }
    let canonical = canonical_pin_key(key);
    if canonical.is_empty() {
        return false;
    }
    // Açık UID yalnızca aynı UID'li (veya joker) eski anahtarla eşleşir.
    if let Some(Some(uid)) = key_uid(key)
        && info.uid != Some(uid)
    {
        return false;
    }
    if canonical.eq_ignore_ascii_case(&info.key) {
        return true;
    }
    let path = info.executable_path.trim();
    if path.is_empty() {
        return false;
    }
    // GUID'li ikonlar registry'den gelen path anahtarıyla da eşleşmelidir.
    canonical.eq_ignore_ascii_case(&pin_key(None, Some(path), key_uid(key).flatten()))
}

/// Bir pin anahtarını kayıtlı ikonlar içinden gerçek exe yoluna çözümler.
/// (Eski `guid:` / `path:` anahtarları ve yeni ham yollar aynı şekilde çalışır.)
pub fn resolve_pin_path(key: &str) -> Option<String> {
    enumerate_tray_icons()
        .iter()
        .find(|icon| matches_pin(icon, key))
        .map(|icon| icon.executable_path.clone())
}

/// İpucundaki ilk anlamlı satırı alır, bidi kontrol karakterlerini temizler.
fn clean_title(raw: Option<&str>, path: &str) -> String {
    if let Some(title) = raw.and_then(|text| {
        text.split(['\r', '\n'])
            .find(|line| {
                !line
                    .trim_matches(|c: char| {
                        c.is_whitespace() || opentaskbar_core::text::is_bidi_control(c)
                    })
                    .is_empty()
            })
            .map(|line| {
                line.trim_matches(|c: char| {
                    c.is_whitespace() || opentaskbar_core::text::is_bidi_control(c)
                })
                .to_owned()
            })
    }) {
        return title;
    }
    Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| loc::t(loc::Key::TrayFallbackAppName).to_owned())
}

/// `NotifyIconSettings` kayıtlarından çalışan/çalışmayan tüm arka plan ikonlarını okur.
///
/// Kayıt defteri anlık görüntüsü döndürülür; klasör ön ekine göre filtreleme
/// yapılmaz, yalnızca bilinen yardımcı süreçler ayıklanır. Tekrarlar kanonik
/// pin anahtarı (GUID, küçük yol, UID) üzerinden ayıklanır.
pub fn enumerate_tray_icons() -> Vec<TrayIconInfo> {
    enumerate_tray_icons_impl(false)
}

/// Includes Explorer's cached tray artwork for notification-area snapshots.
pub fn enumerate_tray_icons_with_artwork() -> Vec<TrayIconInfo> {
    enumerate_tray_icons_impl(true)
}

fn enumerate_tray_icons_impl(with_artwork: bool) -> Vec<TrayIconInfo> {
    let Some(root) = open_key(SETTINGS_KEY) else {
        return Vec::new();
    };
    let (subkey_count, _) = key_counts(root);
    let mut folders = known_folders();
    let mut icons = Vec::new();
    // Two notification icons from the same exe can have different UIDs; keep both.
    let mut seen = HashMap::new();

    for index in 0..subkey_count {
        let mut name = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        // SAFETY: `name` çağrı boyunca geçerli; hata kodu kontrol ediliyor.
        let status = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 || name_len == 0 {
            continue;
        }
        let subkey = String::from_utf16_lossy(&name[..name_len as usize]);
        let Some(child) = open_key(&format!("{SETTINGS_KEY}\\{subkey}")) else {
            continue;
        };
        let raw_path = read_reg_string(child, "ExecutablePath");
        let tooltip = read_reg_string(child, "InitialTooltip");
        let icon_guid = read_reg_string(child, "IconGuid");
        let uid = read_uid(child);
        let is_promoted = read_is_promoted(child);
        let snapshot = with_artwork.then(|| read_icon_snapshot(child)).flatten();
        // SAFETY: `child` bu döngü yinelemesinde bir kez açıldı.
        unsafe { RegCloseKey(child) };

        // Resolve each registered folder once per snapshot, including misses.
        if let Some(id) = raw_path
            .as_deref()
            .map(str::trim)
            .filter(|path| path.starts_with('{'))
            .and_then(|path| path.find('}').map(|end| &path[..=end]))
        {
            let id = id.to_ascii_lowercase();
            folders
                .entry(id.clone())
                .or_insert_with(|| resolve_known_folder(&id).unwrap_or_default());
        }
        // Windows 11 uses a 64-bit decimal hash subkey and stores the GUID in
        // `IconGuid`; older Windows versions used the GUID as the subkey name.
        let guid_candidate = icon_guid.as_deref().or(Some(subkey.as_str()));
        let Some(mut icon) = registry_icon_record(
            raw_path.as_deref(),
            tooltip.as_deref(),
            guid_candidate,
            uid,
            is_promoted,
            &folders,
        ) else {
            continue;
        };
        icon.snapshot = snapshot;
        let has_tooltip = tooltip.as_deref().is_some_and(|tip| !tip.trim().is_empty());
        merge_registry_icon(&mut icons, &mut seen, icon, has_tooltip);
    }

    // SAFETY: `root` bu fonksiyonda bir kez açıldı.
    unsafe { RegCloseKey(root) };
    icons.sort_by_key(|a| a.name.to_lowercase());
    icons
}

fn merge_registry_icon(
    icons: &mut Vec<TrayIconInfo>,
    seen: &mut HashMap<(String, Option<u32>), (usize, bool)>,
    icon: TrayIconInfo,
    has_tooltip: bool,
) {
    match seen.entry((icon.key.clone(), icon.uid)) {
        Entry::Occupied(mut entry) => {
            let (idx, previous_has_tooltip) = entry.get_mut();
            let existing = &mut icons[*idx];
            existing.is_promoted |= icon.is_promoted;
            if existing.snapshot.is_none() {
                existing.snapshot = icon.snapshot;
            }
            if has_tooltip && !*previous_has_tooltip {
                existing.name = icon.name;
                *previous_has_tooltip = true;
            }
        }
        Entry::Vacant(entry) => {
            entry.insert((icons.len(), has_tooltip));
            icons.push(icon);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/tray_host_tests.rs"]
mod tests;
