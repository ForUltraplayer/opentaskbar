//! User-scoped `HKCU\Software\Classes\opentaskbar` URI protocol registration.
//!
//! Portable / installer builds (`not(feature = "store")`) can register and unregister
//! `opentaskbar://` under `HKEY_CURRENT_USER\Software\Classes\opentaskbar` so external
//! Command Palettes (PowerToys Command Palette, Flow Launcher, Raycast) and Windows Run
//! can invoke `opentaskbar://...` links directly without admin privileges.
//!
//! Packaged builds (Store feature, or any unpackaged-feature binary running
//! inside an MSIX) declare the protocol in the package manifest
//! (`windows.protocol`) instead of writing HKCU keys; the user-visible
//! capability and security validation are identical in every channel.

use std::path::Path;

use opentaskbar_core::external_command::URI_SCHEME;

/// Registry subkey under `HKEY_CURRENT_USER` for the `opentaskbar://` URI protocol.
pub const PROTOCOL_ROOT_SUBKEY: &str = r"Software\Classes\opentaskbar";
pub const PROTOCOL_ICON_SUBKEY: &str = r"Software\Classes\opentaskbar\DefaultIcon";
pub const PROTOCOL_SHELL_SUBKEY: &str = r"Software\Classes\opentaskbar\shell";
pub const PROTOCOL_OPEN_SUBKEY: &str = r"Software\Classes\opentaskbar\shell\open";
pub const PROTOCOL_COMMAND_SUBKEY: &str = r"Software\Classes\opentaskbar\shell\open\command";
pub const PROTOCOL_DESCRIPTION: &str = "URL:OpenTaskBar Protocol";

/// Formats the `shell\open\command` registry value for `exe_path` (`"C:\...\OpenTaskBar.exe" "%1"`).
/// Rejects empty paths, relative paths, control characters, or embedded double quotes.
#[must_use]
pub fn format_protocol_command(exe_path: &Path) -> Option<String> {
    let text = exe_path.to_str()?.trim();
    if text.is_empty()
        || !exe_path.is_absolute()
        || text.contains('"')
        || text.chars().any(char::is_control)
    {
        return None;
    }
    Some(format!("\"{text}\" \"%1\""))
}

/// Formats the `DefaultIcon` registry value for `exe_path` (`"C:\...\OpenTaskBar.exe",0`).
#[must_use]
pub fn format_default_icon(exe_path: &Path) -> Option<String> {
    let text = exe_path.to_str()?.trim();
    if text.is_empty()
        || !exe_path.is_absolute()
        || text.contains('"')
        || text.chars().any(char::is_control)
    {
        return None;
    }
    Some(format!("\"{text}\",0"))
}

/// Checks whether a stored `shell\open\command` string points to `exe_path` (or any
/// `OpenTaskBar.exe` binary when `expected_exe` is `None`).
#[must_use]
pub fn command_matches_exe(command: &str, expected_exe: Option<&Path>) -> bool {
    let trimmed = command.trim();
    if !trimmed.contains("%1") {
        return false;
    }
    let exe_part = if let Some(rest) = trimmed.strip_prefix('"') {
        let Some((quoted, _)) = rest.split_once('"') else {
            return false;
        };
        quoted
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    };
    if exe_part.is_empty() {
        return false;
    }
    match expected_exe.and_then(Path::to_str) {
        Some(expected) => exe_part.eq_ignore_ascii_case(expected),
        None => exe_part
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("OpenTaskBar.exe")),
    }
}

/// Returns the URI scheme name (`"opentaskbar"`).
#[must_use]
pub const fn scheme_name() -> &'static str {
    URI_SCHEME
}

/// Whether any process argument is an `opentaskbar://` deep link (as opposed
/// to a `--command` CLI invocation). Case-insensitive on the scheme prefix,
/// matching `parse_cli_action`.
#[must_use]
pub fn is_uri_argument(args: &[String]) -> bool {
    args.iter().any(|arg| {
        arg.get(..URI_SCHEME.len() + 3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("opentaskbar://"))
    })
}

/// Reads the shared `UriProtocolEnabled` preference (default on) straight
/// from `settings.json` without starting the settings layer. Used by the
/// thin binary entry point before any UI exists. Identical in every channel.
#[must_use]
pub fn uri_enabled_from_settings() -> bool {
    let path = opentaskbar_core::paths::settings_path();
    opentaskbar_core::settings::try_load_from(&path)
        .map_or(true, |settings| settings.uri_protocol_enabled())
}

#[cfg(not(feature = "store"))]
mod imp {
    use std::path::PathBuf;

    use opentaskbar_core::wide;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW,
        RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };

    use super::{
        PROTOCOL_COMMAND_SUBKEY, PROTOCOL_DESCRIPTION, PROTOCOL_ICON_SUBKEY, PROTOCOL_OPEN_SUBKEY,
        PROTOCOL_ROOT_SUBKEY, PROTOCOL_SHELL_SUBKEY, command_matches_exe, format_default_icon,
        format_protocol_command,
    };

    fn current_exe_path() -> Option<PathBuf> {
        std::env::current_exe().ok()
    }

    fn open_key_read(subkey: &str) -> Option<HKEY> {
        let subkey = wide(subkey);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: null-terminated UTF-16 subkey path; caller closes returned handle.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &raw mut key,
            )
        };
        (status == 0).then_some(key)
    }

    fn create_key_write(subkey: &str) -> Option<HKEY> {
        let subkey = wide(subkey);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: null-terminated UTF-16 subkey path; caller closes returned handle.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &raw mut key,
                std::ptr::null_mut(),
            )
        };
        (status == 0).then_some(key)
    }

    fn read_default_string(key: HKEY) -> Option<String> {
        // SAFETY: two-step Win32 size query + bounded read on a valid open `HKEY`.
        unsafe {
            let mut size = 0u32;
            if RegQueryValueExW(
                key,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut size,
            ) != 0
                || size == 0
            {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(
                key,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                &raw mut size,
            ) != 0
            {
                return None;
            }
            let units: Vec<u16> = buf
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
            Some(String::from_utf16_lossy(&units[..end]))
        }
    }

    fn write_string(key: HKEY, name: Option<&str>, value: &str) -> bool {
        let wide_name = name.map(wide);
        let name_ptr = wide_name.as_ref().map_or(std::ptr::null(), Vec::as_ptr);
        let wide_value = wide(value);
        // SAFETY: null-terminated UTF-16 name (or NULL for default value) and UTF-16 data.
        unsafe {
            RegSetValueExW(
                key,
                name_ptr,
                0,
                REG_SZ,
                wide_value.as_ptr().cast(),
                (wide_value.len() * 2) as u32,
            ) == 0
        }
    }

    /// Returns `true` when the `opentaskbar://` capability is available in
    /// this channel: via HKCU registration when unpackaged, or via the
    /// package manifest's `windows.protocol` extension when packaged
    /// (feature parity: the capability exists in every channel, only the
    /// registration mechanism differs).
    #[must_use]
    pub fn is_supported() -> bool {
        true
    }

    /// Returns `true` when the protocol is currently registered: the HKCU
    /// command key unpackaged, or the installed package manifest packaged.
    #[must_use]
    pub fn is_registered() -> bool {
        if crate::app_identity::is_packaged() {
            return true;
        }
        let Some(key) = open_key_read(PROTOCOL_COMMAND_SUBKEY) else {
            return false;
        };
        let command = read_default_string(key);
        // SAFETY: closing the handle opened by `open_key_read`.
        unsafe {
            RegCloseKey(key);
        }
        let Some(command) = command else {
            return false;
        };
        command_matches_exe(&command, current_exe_path().as_deref())
            || command_matches_exe(&command, None)
    }

    /// Registers `HKCU\Software\Classes\opentaskbar` pointing to the current `OpenTaskBar.exe`.
    /// Packaged installs register via the manifest instead, so HKCU writes
    /// are refused there (they would land in the virtualized package hive).
    pub fn register() -> Result<(), &'static str> {
        if crate::app_identity::is_packaged() {
            return Err("UriProtocolStoreManaged");
        }
        let exe = current_exe_path().ok_or("UriProtocolWriteError")?;
        let command = format_protocol_command(&exe).ok_or("UriProtocolWriteError")?;
        let icon = format_default_icon(&exe).ok_or("UriProtocolWriteError")?;

        let root = create_key_write(PROTOCOL_ROOT_SUBKEY).ok_or("UriProtocolWriteError")?;
        let root_ok = write_string(root, None, PROTOCOL_DESCRIPTION)
            && write_string(root, Some("URL Protocol"), "");
        // SAFETY: closing owned key handle.
        unsafe {
            RegCloseKey(root);
        }
        if !root_ok {
            return Err("UriProtocolWriteError");
        }

        let icon_key = create_key_write(PROTOCOL_ICON_SUBKEY).ok_or("UriProtocolWriteError")?;
        let icon_ok = write_string(icon_key, None, &icon);
        // SAFETY: closing owned key handle.
        unsafe {
            RegCloseKey(icon_key);
        }
        if !icon_ok {
            return Err("UriProtocolWriteError");
        }

        let cmd_key = create_key_write(PROTOCOL_COMMAND_SUBKEY).ok_or("UriProtocolWriteError")?;
        let cmd_ok = write_string(cmd_key, None, &command);
        // SAFETY: closing owned key handle.
        unsafe {
            RegCloseKey(cmd_key);
        }
        if !cmd_ok {
            return Err("UriProtocolWriteError");
        }

        opentaskbar_core::log::info("Registered user-scoped opentaskbar:// URI protocol.");
        Ok(())
    }

    /// Removes `HKCU\Software\Classes\opentaskbar` and its child subkeys.
    /// Packaged installs are manifest-managed; HKCU deletion is refused.
    pub fn unregister() -> Result<(), &'static str> {
        if crate::app_identity::is_packaged() {
            return Err("UriProtocolStoreManaged");
        }
        // Delete child keys bottom-up so `RegDeleteKeyW` succeeds without requiring `RegDeleteTreeW`.
        for subkey in [
            PROTOCOL_COMMAND_SUBKEY,
            PROTOCOL_OPEN_SUBKEY,
            PROTOCOL_SHELL_SUBKEY,
            PROTOCOL_ICON_SUBKEY,
            PROTOCOL_ROOT_SUBKEY,
        ] {
            let wide_subkey = wide(subkey);
            // SAFETY: deleting our own HKCU subkeys; missing keys return ERROR_FILE_NOT_FOUND (2).
            let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide_subkey.as_ptr()) };
            if status != 0 && status != 2 {
                return Err("UriProtocolWriteError");
            }
        }
        opentaskbar_core::log::info("Unregistered user-scoped opentaskbar:// URI protocol.");
        Ok(())
    }
}

#[cfg(feature = "store")]
mod imp {
    /// Store builds declare the protocol in the MSIX manifest
    /// (`windows.protocol` extension in `AppxManifest.Rust.xml`), so the
    /// capability is supported in this channel exactly as in unpackaged
    /// builds — only the registration mechanism differs. Direct HKCU writes
    /// stay disabled (they would be virtualized into the package hive).
    #[must_use]
    pub const fn is_supported() -> bool {
        true
    }

    /// Manifest registration is active while the package is installed.
    #[must_use]
    pub fn is_registered() -> bool {
        crate::app_identity::is_packaged()
    }

    /// Store builds never write to `HKCU\Software\Classes`.
    pub const fn register() -> Result<(), &'static str> {
        Err("UriProtocolStoreManaged")
    }

    /// Store builds never delete from `HKCU\Software\Classes`.
    pub const fn unregister() -> Result<(), &'static str> {
        Err("UriProtocolStoreManaged")
    }
}

#[cfg_attr(feature = "store", allow(unused_imports))]
pub use imp::{is_registered, is_supported, register, unregister};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn formats_valid_protocol_command_and_icon() {
        let exe = PathBuf::from(r"C:\Program Files\OpenTaskBar\OpenTaskBar.exe");
        assert_eq!(
            format_protocol_command(&exe).as_deref(),
            Some(r#""C:\Program Files\OpenTaskBar\OpenTaskBar.exe" "%1""#)
        );
        assert_eq!(
            format_default_icon(&exe).as_deref(),
            Some(r#""C:\Program Files\OpenTaskBar\OpenTaskBar.exe",0"#)
        );
    }

    #[test]
    fn rejects_relative_or_unsafe_exe_paths() {
        assert_eq!(format_protocol_command(Path::new("OpenTaskBar.exe")), None);
        assert_eq!(
            format_protocol_command(Path::new(r#"C:\Bad"Path\OpenTaskBar.exe"#)),
            None
        );
        assert_eq!(
            format_protocol_command(Path::new("C:\\Bad\nPath\\OpenTaskBar.exe")),
            None
        );
    }

    #[test]
    fn matches_registered_command_strings() {
        let exe = Path::new(r"C:\Program Files\OpenTaskBar\OpenTaskBar.exe");
        let cmd = r#""C:\Program Files\OpenTaskBar\OpenTaskBar.exe" "%1""#;
        assert!(command_matches_exe(cmd, Some(exe)));
        assert!(command_matches_exe(cmd, None));
        assert!(!command_matches_exe(
            r#""C:\Program Files\OpenTaskBar\OpenTaskBar.exe""#,
            Some(exe)
        ));
        assert!(!command_matches_exe(
            r#""C:\Other\App.exe" "%1""#,
            Some(exe)
        ));
        assert!(!command_matches_exe(r#""C:\Other\App.exe" "%1""#, None));
    }

    #[test]
    fn store_build_stubs_disable_hkcu_writes() {
        #[cfg(feature = "store")]
        {
            // Supported via the manifest protocol extension; registration
            // is active exactly while running packaged (a cargo test
            // binary never is). HKCU writes stay disabled in this channel.
            assert!(is_supported());
            assert!(!is_registered());
            assert_eq!(register(), Err("UriProtocolStoreManaged"));
            assert_eq!(unregister(), Err("UriProtocolStoreManaged"));
        }
        assert_eq!(scheme_name(), "opentaskbar");
    }
}
