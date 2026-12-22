//! Installed app enumeration for the app-group editor.
//!
//! [`enumerate_installed_apps`] walks the shell's app list — the same view the
//! Start menu's "All apps" page shows, with the same localized names — and maps
//! every entry to the launch spec, icon source, and identity keys the dock and
//! the editor work with. A recursive Start-menu shortcut scan is the fallback
//! when the shell app list is unavailable. Everything here is blocking and
//! COM-bound: call it from a worker thread, never the UI thread.
//!
//! Pure helpers (parsing-name classification, known-folder prefix parsing,
//! exclusion rules, dedupe, sort) are split out and unit-tested without COM;
//! [`AppIdentityKeys::matches_spec`] is the one matching entry point that may
//! touch the filesystem or COM because it resolves the stored spec through the
//! pin importer.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use opentaskbar_core::text::fold_search_text;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_Programs,
    IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SHGetKnownFolderItem,
    SHGetKnownFolderPath, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{GUID, Interface};

use super::com::ComApartment;
use super::icon_cache;
use super::pins::{
    self, APPS_FOLDER_CLSID_PREFIX, APPS_FOLDER_PREFIX, PKEY_APPUSERMODEL_ID,
    PKEY_LINK_TARGET_PARSING_PATH, PinnedApp,
};

// ============================================================================================
// Public data model
// ============================================================================================

/// One app offered by the group editor.
#[derive(Clone, Debug)]
pub struct InstalledApp {
    /// Localized display name, as the Start menu shows it.
    pub name: String,
    /// Launch spec stored in group members: `shell:AppsFolder\<id>`, an
    /// absolute executable path, or (fallback scan) a shortcut path.
    pub launch_spec: String,
    /// Icon source the icon cache resolves for the tile icon.
    pub icon_source: String,
    /// Lowercased identity keys used to match stored dock/group specs.
    pub identity: AppIdentityKeys,
}

/// Lowercased identity keys of one app, matched case-insensitively.
///
/// Every key is optional because different app kinds expose different
/// identities: packaged apps only have an AUMID, classic apps have shortcut
/// and/or target paths, and shell app-list entries carry the AppsFolder
/// parsing name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppIdentityKeys {
    /// Explicit or packaged AppUserModelID when known.
    pub aumid: Option<String>,
    /// Resolved absolute target path (usually an executable) when known.
    pub exe_path: Option<String>,
    /// Shortcut path backing the entry when known.
    pub shortcut_path: Option<String>,
    /// AppsFolder parsing name when the entry came from the shell app list.
    pub apps_folder_parsing_name: Option<String>,
}

impl AppIdentityKeys {
    /// True when `spec` — a stored dock/group spec: a `.lnk` path, an
    /// executable path, or `shell:AppsFolder\<id>` — names this app.
    ///
    /// Key comparisons answer most specs without touching the system; anything
    /// else is resolved through the pin importer, which may read the
    /// filesystem and use COM (shortcut resolution, packaged-app lookups).
    /// The editor calls this once per member on a worker thread.
    pub fn matches_spec(&self, spec: &str) -> bool {
        let spec = spec.trim();
        if spec.is_empty() {
            return false;
        }
        if self.matches_spec_by_keys(spec) {
            return true;
        }
        pins::pin_from_path(spec)
            .as_ref()
            .is_some_and(|pin| self.matches_resolved_pin(pin))
    }

    /// Pure fast path: the spec is literally one of the stored keys.
    fn matches_spec_by_keys(&self, spec: &str) -> bool {
        let key_matches = |key: &Option<String>| {
            key.as_deref()
                .is_some_and(|key| pins::eq_ignore_unicode_case(key, spec))
        };
        if key_matches(&self.aumid)
            || key_matches(&self.exe_path)
            || key_matches(&self.shortcut_path)
        {
            return true;
        }
        // `shell:AppsFolder\<parsing name>` (and the CLSID form) name an
        // app-list item by its parsing name.
        if let Some(parsing) = self.apps_folder_parsing_name.as_deref()
            && let Some(tail) = apps_folder_tail(spec)
            && pins::eq_ignore_unicode_case(parsing, tail)
        {
            return true;
        }
        // A plain `shell:AppsFolder\<aumid>` spec matches the AUMID key.
        if let (Some(aumid), Some(spec_id)) = (self.aumid.as_deref(), pins::apps_folder_id(spec)) {
            return aumid.eq_ignore_ascii_case(spec_id);
        }
        false
    }

    /// Compares a resolved spec with the stored keys through the pin
    /// importer's identity rules (AUMID, resolved target, frame-host and
    /// shared-launcher guards included).
    fn matches_resolved_pin(&self, pin: &PinnedApp) -> bool {
        pins::pins_share_identity(pin, &self.as_pin())
    }

    /// The stored keys as a pin importer record, for identity comparison.
    fn as_pin(&self) -> PinnedApp {
        let launch_path = self
            .apps_folder_parsing_name
            .as_ref()
            .map(|parsing| format!("{APPS_FOLDER_PREFIX}{parsing}"))
            .or_else(|| self.shortcut_path.clone().or_else(|| self.exe_path.clone()))
            .unwrap_or_default();
        PinnedApp {
            name: String::new(),
            launch_path,
            target_exe: self.exe_path.clone(),
            aumid: self.aumid.clone(),
            icon_source: String::new(),
        }
    }
}

/// The tail of an AppsFolder spec (`shell:AppsFolder\...` or the CLSID form),
/// or `None` when the spec is not an AppsFolder spec. The prefixes are ASCII,
/// so the comparison is byte-wise and case-insensitive.
fn apps_folder_tail(spec: &str) -> Option<&str> {
    for prefix in [APPS_FOLDER_PREFIX, APPS_FOLDER_CLSID_PREFIX] {
        let head = prefix.as_bytes();
        if spec.len() >= head.len()
            && spec.as_bytes()[..head.len()]
                .iter()
                .zip(head)
                .all(|(byte, prefix)| byte.eq_ignore_ascii_case(prefix))
        {
            return Some(&spec[head.len()..]);
        }
    }
    None
}

// ============================================================================================
// Enumeration
// ============================================================================================

/// Enumerates installed apps for the editor: the shell's app list, falling
/// back to a recursive Start-menu shortcut scan when that list is
/// unavailable. Blocking; COM initialized on the calling thread; call from a
/// worker thread. Deduped by identity and sorted by folded display name.
pub fn enumerate_installed_apps() -> Vec<InstalledApp> {
    let com = ComApartment::sta();
    let apps = match com {
        Some(_com) => {
            let entries = unsafe { collect_apps_folder_entries() };
            match entries {
                Some(items) if !items.is_empty() => resolve_apps_folder_targets(items)
                    .iter()
                    .filter_map(installed_app_from_apps_folder_entry)
                    .collect(),
                _ => fallback_programs_apps(),
            }
        }
        None => fallback_programs_apps(),
    };
    finalize_installed_apps(apps)
}

/// One enumerated shell app-list item, with the shell properties and resolved
/// targets the pure mapping needs.
#[derive(Clone, Debug, Default)]
struct AppsFolderEntry {
    /// Localized display name (`SIGDN_NORMALDISPLAY`).
    display_name: String,
    /// Parsing name (`SIGDN_PARSINGNAME`).
    parsing_name: String,
    /// `System.AppUserModel.ID` property when present.
    aumid_property: Option<String>,
    /// `System.Link.TargetParsingPath` property when present.
    link_target: Option<String>,
    /// Absolute target of a path-shaped parsing name when it exists on disk.
    resolved_target: Option<String>,
}

/// Enumerates the shell app list; `None` means the query failed so the caller
/// falls back to the shortcut scan.
///
/// # Safety
///
/// The caller must hold a COM STA on this thread for the shell interfaces.
unsafe fn collect_apps_folder_entries() -> Option<Vec<AppsFolderEntry>> {
    // SAFETY: the caller holds a COM STA; every interface and string buffer
    // below is released before the function returns.
    unsafe {
        let root: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).ok()?;
        let items = root
            .BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            .ok()?;
        let mut entries = Vec::new();
        loop {
            let mut slot = [None];
            let mut fetched = 0u32;
            match items.Next(&mut slot, Some(&raw mut fetched)) {
                Ok(()) if fetched > 0 => {}
                // Exhausted normally.
                Ok(()) => break,
                // A partial enumeration is a failed query; the shortcut scan
                // is a better answer than half a list.
                Err(_) => return None,
            }
            let Some(item) = slot[0].take() else {
                break;
            };
            let display_name = shell_item_name(&item, SIGDN_NORMALDISPLAY);
            let parsing_name = shell_item_name(&item, SIGDN_PARENTRELATIVEPARSING);
            if parsing_name.is_empty() {
                continue;
            }
            let (aumid_property, link_target) = shell_item_properties(&item);
            entries.push(AppsFolderEntry {
                display_name,
                parsing_name,
                aumid_property,
                link_target,
                resolved_target: None,
            });
        }
        Some(entries)
    }
}

/// Localized display name of a shell item, or an empty string on failure.
///
/// # Safety
///
/// The caller must hold a COM STA on this thread; `item` is a live shell item.
unsafe fn shell_item_name(item: &IShellItem, kind: SIGDN) -> String {
    // SAFETY: the name buffer is owned by the caller and freed below.
    unsafe {
        item.GetDisplayName(kind)
            .ok()
            .and_then(|raw| {
                let text = raw.to_string().ok();
                CoTaskMemFree(Some(raw.0.cast()));
                text
            })
            .unwrap_or_default()
    }
}

/// Reads the `System.AppUserModel.ID` and `System.Link.TargetParsingPath`
/// string properties of a shell item when present.
///
/// # Safety
///
/// The caller must hold a COM STA on this thread; `item` is a live shell item.
unsafe fn shell_item_properties(item: &IShellItem) -> (Option<String>, Option<String>) {
    let Ok(item2) = item.cast::<IShellItem2>() else {
        return (None, None);
    };
    let read = |key: &windows::Win32::Foundation::PROPERTYKEY| {
        // SAFETY: the property string is owned by the caller and freed below.
        unsafe {
            item2
                .GetString(key)
                .ok()
                .and_then(|raw| {
                    let text = raw.to_string().ok();
                    CoTaskMemFree(Some(raw.0.cast()));
                    text
                })
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        }
    };
    (
        read(&PKEY_APPUSERMODEL_ID),
        read(&PKEY_LINK_TARGET_PARSING_PATH),
    )
}

/// Resolves known-folder prefixes and file existence for every path-shaped
/// parsing name, so the pure mapping never touches the filesystem.
fn resolve_apps_folder_targets(mut items: Vec<AppsFolderEntry>) -> Vec<AppsFolderEntry> {
    let mut roots: HashMap<String, Option<String>> = HashMap::new();
    for item in &mut items {
        match classify_parsing_name(&item.parsing_name) {
            Some(ParsingNameKind::KnownFolderRelative { guid, .. }) => {
                let root = roots
                    .entry(guid.to_ascii_lowercase())
                    .or_insert_with(|| known_folder_root(guid))
                    .clone();
                item.resolved_target = root.and_then(|root| {
                    let relative = known_folder_relative_path(&item.parsing_name)?;
                    let path = std::path::PathBuf::from(root).join(relative.replace('/', "\\"));
                    path.is_file().then(|| path.to_string_lossy().into_owned())
                });
            }
            Some(ParsingNameKind::AbsolutePath(path)) => {
                item.resolved_target = Path::new(path).is_file().then(|| path.to_owned());
            }
            _ => {}
        }
    }
    items
}

/// Absolute path of a known folder by its `{GUID}` text, when registered.
fn known_folder_root(guid_text: &str) -> Option<String> {
    let guid = parse_shell_guid(guid_text)?;
    // SAFETY: the shell allocates the folder string with the COM task
    // allocator; nothing else outlives the call.
    unsafe {
        let Ok(path) = SHGetKnownFolderPath(&raw const guid, KF_FLAG_DEFAULT, None) else {
            return None;
        };
        let root = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        root.filter(|root| !root.is_empty())
    }
}

/// The AppsFolder item from `entry`, or `None` when the item is not an app the
/// editor should offer (URLs, documents, uninstallers).
fn installed_app_from_apps_folder_entry(entry: &AppsFolderEntry) -> Option<InstalledApp> {
    let parsing_name = entry.parsing_name.trim();
    let kind = classify_parsing_name(parsing_name)?;
    if entry.display_name.trim().is_empty() {
        return None;
    }
    let apps_folder_spec = || format!("{APPS_FOLDER_PREFIX}{parsing_name}");
    let lower = |value: Option<&str>| value.map(str::to_lowercase);

    let link_target = entry.link_target.as_deref().map(str::trim);
    let aumid = entry
        .aumid_property
        .as_deref()
        .map(str::trim)
        .filter(|value| looks_like_aumid(value))
        .map(str::to_lowercase)
        .or_else(|| match kind {
            ParsingNameKind::Aumid(aumid) => Some(aumid.to_lowercase()),
            _ => None,
        });

    let (launch_spec, exe_path, shortcut_path) = match kind {
        ParsingNameKind::Url => return None,
        ParsingNameKind::KnownFolderRelative { relative, .. }
        | ParsingNameKind::AbsolutePath(relative) => {
            if is_excluded_item_path(relative) {
                return None;
            }
            let resolved = entry.resolved_target.as_deref().map(str::trim);
            let is_exe = |target: &str| {
                Path::new(target)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            };
            let is_shortcut = |target: &str| {
                Path::new(target)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            };
            match resolved {
                // An existing executable target is stored as its absolute path.
                Some(target) if is_exe(target) => {
                    (target.to_owned(), Some(target.to_lowercase()), None)
                }
                _ => (
                    apps_folder_spec(),
                    lower(link_target),
                    resolved
                        .filter(|target| is_shortcut(target))
                        .map(str::to_lowercase),
                ),
            }
        }
        ParsingNameKind::Aumid(_) => (apps_folder_spec(), lower(link_target), None),
        ParsingNameKind::ShellNamespace => (apps_folder_spec(), None, None),
    };
    if link_target.is_some_and(is_excluded_item_path) {
        return None;
    }
    Some(InstalledApp {
        name: entry.display_name.trim().to_owned(),
        launch_spec: launch_spec.clone(),
        icon_source: launch_spec,
        identity: AppIdentityKeys {
            aumid,
            exe_path,
            shortcut_path,
            apps_folder_parsing_name: Some(parsing_name.to_lowercase()),
        },
    })
}

/// Fallback: recursive `.lnk` scan of the per-user and common Start-menu
/// program folders, resolved through the pin importer.
fn fallback_programs_apps() -> Vec<InstalledApp> {
    let _com = ComApartment::sta();
    let mut apps = Vec::new();
    for folder in [FOLDERID_Programs, FOLDERID_CommonPrograms] {
        // SAFETY: the shell allocates the known-folder string with the COM
        // task allocator.
        let root = unsafe {
            SHGetKnownFolderPath(&raw const folder, KF_FLAG_DEFAULT, None)
                .ok()
                .and_then(|path| {
                    let value = path.to_string().ok();
                    CoTaskMemFree(Some(path.0.cast()));
                    value
                })
        };
        if let Some(root) = root {
            collect_shortcut_apps(Path::new(&root), &mut apps, 0);
        }
    }
    apps
}

/// Maximum Start-menu recursion depth for the fallback scan.
const MAX_START_MENU_DEPTH: usize = 5;

/// Recursive shortcut collector with a depth bound (Start-menu trees are shallow).
fn collect_shortcut_apps(directory: &Path, out: &mut Vec<InstalledApp>, depth: usize) {
    if depth > MAX_START_MENU_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_shortcut_apps(&path, out, depth + 1);
            continue;
        }
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Some(shortcut) = path.to_str() else {
            continue;
        };
        if is_excluded_item_path(shortcut) {
            continue;
        }
        let Some(pin) = pins::pin_from_path(shortcut) else {
            continue;
        };
        if pin.target_exe.as_deref().is_some_and(is_excluded_item_path) {
            continue;
        }
        out.push(InstalledApp {
            name: pin.name.clone(),
            launch_spec: shortcut.to_owned(),
            icon_source: pin.icon_source,
            identity: AppIdentityKeys {
                aumid: pin.aumid.as_deref().map(str::to_lowercase),
                exe_path: pin.target_exe.as_deref().map(str::to_lowercase),
                shortcut_path: Some(shortcut.to_lowercase()),
                apps_folder_parsing_name: None,
            },
        });
    }
}

// ============================================================================================
// Pure helpers: parsing-name classification
// ============================================================================================

/// Shape of an AppsFolder parsing name.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ParsingNameKind<'a> {
    /// `http:`, `https:`, `ms-settings:`-style protocol links: not apps.
    Url,
    /// A packaged or explicit AppUserModelID (`Family!App`, ...).
    Aumid(&'a str),
    /// `{KNOWNFOLDERID}\relative\path.ext` shell app-list item.
    KnownFolderRelative { guid: &'a str, relative: &'a str },
    /// A plain absolute filesystem path.
    AbsolutePath(&'a str),
    /// A `::{CLSID}` shell namespace item.
    ShellNamespace,
}

/// Classifies an AppsFolder parsing name; `None` means the item is unusable.
fn classify_parsing_name(parsing_name: &str) -> Option<ParsingNameKind<'_>> {
    let name = parsing_name.trim();
    if name.is_empty() {
        return None;
    }
    if name.starts_with("::{") {
        return Some(ParsingNameKind::ShellNamespace);
    }
    if name.starts_with('{')
        && let Some((guid, relative)) = split_known_folder_relative(name)
        && parse_shell_guid(guid).is_some()
    {
        return Some(ParsingNameKind::KnownFolderRelative { guid, relative });
    }
    // A drive path (`C:\...`) or an absolute/UNC path is a filesystem item.
    let is_drive =
        name.len() >= 3 && name.as_bytes()[1] == b':' && name.as_bytes()[0].is_ascii_alphabetic();
    if is_drive || name.starts_with('\\') {
        return Some(ParsingNameKind::AbsolutePath(name));
    }
    if name.contains(':') {
        // Anything else with a colon is a protocol URL (`http:`, `ms-settings:`).
        return Some(ParsingNameKind::Url);
    }
    if name.contains(['\\', '/']) {
        // Path-shaped but neither absolute nor known-folder relative.
        return None;
    }
    Some(ParsingNameKind::Aumid(name))
}

/// Splits `{GUID}\relative` into its guid and relative parts.
fn split_known_folder_relative(name: &str) -> Option<(&str, &str)> {
    let guid_end = name.find('}')?;
    let relative = name[guid_end + 1..].strip_prefix('\\')?;
    Some((&name[..=guid_end], relative))
}

/// Relative path of a `{KNOWNFOLDERID}\relative` parsing name.
fn known_folder_relative_path(parsing_name: &str) -> Option<&str> {
    split_known_folder_relative(parsing_name.trim()).map(|(_, relative)| relative)
}

/// Parses `{8-4-4-4-12}` hexadecimal GUID text.
fn parse_shell_guid(text: &str) -> Option<GUID> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    let groups: Vec<&str> = inner.split('-').collect();
    let group_lengths = [8, 4, 4, 4, 12];
    if groups.len() != group_lengths.len()
        || !groups.iter().zip(group_lengths).all(|(group, len)| {
            group.len() == len && group.chars().all(|ch| ch.is_ascii_hexdigit())
        })
    {
        return None;
    }
    let digits = groups.concat();
    Some(GUID::from_u128(u128::from_str_radix(&digits, 16).ok()?))
}

/// True when a shell string is AppUserModelID-shaped (no path or URL parts).
fn looks_like_aumid(value: &str) -> bool {
    !value.is_empty()
        && !value
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, ':' | '/' | '\\'))
}

// ============================================================================================
// Pure helpers: exclusion rules
// ============================================================================================

/// Document extensions offered as "apps" by mistake.
const EXCLUDED_DOCUMENT_EXTENSIONS: &[&str] =
    &["txt", "pdf", "chm", "html", "htm", "url", "rtf", "md"];

/// File-name prefixes of uninstaller executables.
const EXCLUDED_UNINSTALL_PREFIXES: &[&str] = &["unins", "uninstall"];

/// True when a path is not an app the editor should offer: documents
/// (`.txt`, `.pdf`, `.chm`, `.html`, `.htm`, `.url`, `.rtf`, `.md`) and
/// uninstaller executables (`unins*.exe`, `uninstall*.exe`).
fn is_excluded_item_path(path: &str) -> bool {
    let file_name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    let (stem, extension) = file_name
        .split_once('.')
        .map_or((file_name, ""), |(stem, ext)| (stem, ext));
    let extension = extension.trim();
    if EXCLUDED_DOCUMENT_EXTENSIONS
        .iter()
        .any(|excluded| excluded.eq_ignore_ascii_case(extension))
    {
        return true;
    }
    extension.eq_ignore_ascii_case("exe")
        && EXCLUDED_UNINSTALL_PREFIXES
            .iter()
            .any(|prefix| stem.to_ascii_lowercase().starts_with(prefix))
}

// ============================================================================================
// Pure helpers: dedupe and sort
// ============================================================================================

/// Display-name quality: a shell fallback that echoes the raw parsing name
/// ranks below a real localized name; an empty name ranks lowest.
fn display_name_rank(name: &str, parsing_name: Option<&str>) -> u8 {
    let name = name.trim();
    if name.is_empty() {
        return 0;
    }
    if parsing_name
        .map(str::trim)
        .is_some_and(|parsing| name.eq_ignore_ascii_case(parsing))
    {
        return 1;
    }
    2
}

/// The pin importer record of an installed app, for identity comparison.
fn installed_app_pin(app: &InstalledApp) -> PinnedApp {
    PinnedApp {
        name: app.name.clone(),
        launch_path: app.launch_spec.clone(),
        target_exe: app.identity.exe_path.clone(),
        aumid: app.identity.aumid.clone(),
        icon_source: app.icon_source.clone(),
    }
}

/// Collapses entries that share an app identity, keeping the entry with the
/// better display name (first-seen wins ties), then sorts by folded name.
fn finalize_installed_apps(apps: Vec<InstalledApp>) -> Vec<InstalledApp> {
    let mut deduped: Vec<InstalledApp> = Vec::with_capacity(apps.len());
    for app in apps {
        let pin = installed_app_pin(&app);
        let rank = |app: &InstalledApp| {
            display_name_rank(&app.name, app.identity.apps_folder_parsing_name.as_deref())
        };
        let candidate_rank = rank(&app);
        let existing = deduped
            .iter_mut()
            .find(|existing| pins::pins_share_identity(&installed_app_pin(existing), &pin));
        match existing {
            Some(existing) => {
                if candidate_rank > rank(existing) {
                    *existing = app;
                }
            }
            None => deduped.push(app),
        }
    }
    deduped.sort_by(|a, b| {
        fold_search_text(&a.name)
            .cmp(&fold_search_text(&b.name))
            .then_with(|| a.launch_spec.cmp(&b.launch_spec))
    });
    deduped
}

// ============================================================================================
// Icon rasterization
// ============================================================================================

/// Largest icon rasterization size the icon cache supports.
const MAX_ICON_PX: u32 = 256;

/// Rasterizes an [`InstalledApp::icon_source`] to premultiplied BGRA pixels —
/// the same buffers the dock composites — at `px x px` device pixels.
///
/// The exact requested device size is passed through (clamped into the icon
/// cache's supported 1..256 range) so tiles stay crisp at any DPI; results
/// are cached per (icon source, size) by the icon cache. Blocking; call off
/// the UI thread.
pub fn rasterize_app_icon(icon_source: &str, px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let spec = icon_source.trim();
    if spec.is_empty() || px == 0 {
        return None;
    }
    let px = px.min(MAX_ICON_PX);
    let candidates = [spec.to_owned()];
    icon_cache::resolve_first_valid(&candidates, px)
        .map(|raw| (raw.width, raw.height, raw.pixels.to_vec()))
}

#[cfg(test)]
#[path = "../tests/unit/installed_apps_tests.rs"]
mod tests;
