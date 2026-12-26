//! Windows-native UI font resolution and user font selection.
//!
//! By default the app asks Windows which font it uses for menus
//! (`NONCLIENTMETRICSW.lfMenuFont`) and builds a DirectWrite family list with
//! conservative fallbacks. The user can override that from Settings -> Themes with
//! any font installed on the system or with a family downloaded into the app's own
//! store; the choice is persisted in `settings.json` as a plain family name.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::expect_used)]
#![allow(clippy::map_unwrap_or)]

use std::borrow::Cow;
use std::mem::size_of;
use std::path::Path;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};

mod cache;
mod downloaded;
pub use cache::TextCache;
use downloaded::DownloadedFamily;

use super::tokens::TypeRole;
use opentaskbar_core::settings::DockSettings;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::core::{BOOL, HSTRING};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SystemParametersInfoW,
};

const DEFAULT_FONT_SIZE: f32 = 13.0;
static NATIVE_FACE: OnceLock<String> = OnceLock::new();
static INSTALLED_FONTS: OnceLock<Vec<String>> = OnceLock::new();
static FONT_SIZE_CENTI: AtomicU32 = AtomicU32::new((DEFAULT_FONT_SIZE * 100.0) as u32);
static SELECTED_FAMILY: RwLock<Option<SelectedFamily>> = RwLock::new(None);

/// The user's choice, resolved to something that can be rendered.
#[derive(Clone)]
enum SelectedFamily {
    /// Present in the system collection.
    Installed(String),
    /// Loaded from the app's own store.
    Downloaded(Arc<DownloadedFamily>),
}

impl SelectedFamily {
    fn name(&self) -> &str {
        match self {
            Self::Installed(name) => name,
            Self::Downloaded(font) => font.family,
        }
    }
}

fn selection() -> Option<SelectedFamily> {
    SELECTED_FAMILY.read().expect("font lock poisoned").clone()
}

fn selected_family() -> Option<String> {
    selection().map(|selected| selected.name().to_owned())
}

/// Canonical installed name for `name`, resolved through the DirectWrite
/// collection's family index instead of scanning the materialized list.
fn installed_family(name: &str) -> Option<String> {
    with_system_collection(|collection| unsafe {
        let mut index = 0u32;
        let mut exists = BOOL(0);
        if collection
            .FindFamilyName(&HSTRING::from(name), &mut index, &mut exists)
            .is_err()
            || !exists.as_bool()
        {
            return None;
        }
        family_name(collection, index)
    })?
}

/// `true` when the DirectWrite system collection contains `name` (case-insensitive).
/// Answers from the collection's family index without materializing every family name.
pub(crate) fn font_family_installed(name: &str) -> bool {
    with_system_collection(|collection| unsafe {
        let mut index = 0u32;
        let mut exists = BOOL(0);
        collection
            .FindFamilyName(&HSTRING::from(name), &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
    })
    .unwrap_or(false)
}

/// Runs `f` against the DirectWrite system font collection, balancing COM
/// initialization for the calling thread.
fn with_system_collection<R>(f: impl FnOnce(&IDWriteFontCollection) -> R) -> Option<R> {
    // The bundled Inter faces must be registered before the collection is
    // first queried: the resolved UI family is cached for the process, so a
    // process that renders before `apply_settings` ran (tests, tools) would
    // otherwise pin a system fallback for its whole lifetime.
    #[cfg(any(test, feature = "testing"))]
    ensure_inter_fonts();
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // `RPC_E_CHANGED_MODE` means the thread already lives in another
        // apartment: this call added no reference, so it must not uninitialize
        // the owner's. Only S_OK/S_FALSE balance with CoUninitialize.
        let initialized = hr.is_ok();
        let result = (|| {
            let factory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let collection = system_collection(&factory)?;
            Some(f(&collection))
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// Selects the UI family by name. An installed family wins over a downloaded one
/// of the same name; a family that is neither leaves the default in place.
pub fn set_selected_family(family: &str) {
    let current = selection();
    let selected = resolve_selection(
        family,
        current.as_ref(),
        &opentaskbar_core::google_fonts::store_dir(),
    );
    *SELECTED_FAMILY.write().expect("font lock poisoned") = selected;
}

/// Reads and validates the stored files only when they are not the ones `current`
/// was loaded from, so repeated settings reloads stay cheap.
fn resolve_selection(
    family: &str,
    current: Option<&SelectedFamily>,
    store: &Path,
) -> Option<SelectedFamily> {
    let family = family.trim();
    if family.is_empty() {
        return None;
    }
    if let Some(installed) = installed_family(family) {
        return Some(SelectedFamily::Installed(installed));
    }
    open_downloaded(
        opentaskbar_core::google_fonts::catalog_family(family)?,
        current,
        store,
    )
}

fn open_downloaded(
    family: &'static str,
    current: Option<&SelectedFamily>,
    store: &Path,
) -> Option<SelectedFamily> {
    if let Some(SelectedFamily::Downloaded(font)) = current
        && font.family == family
        && font.is_current(store)
    {
        return current.cloned();
    }
    DownloadedFamily::open(store, family).map(|font| SelectedFamily::Downloaded(Arc::new(font)))
}

/// `true` when `family` is selected and can be rendered.
pub fn uses_family(family: &str) -> bool {
    selection().is_some_and(|selected| selected.name().eq_ignore_ascii_case(family))
}

/// The catalog family named by `family` when it has to come from the app's own
/// store: it belongs to the catalog and is not installed on the system.
pub fn downloadable_family(family: &str) -> Option<&'static str> {
    opentaskbar_core::google_fonts::catalog_family(family)
        .filter(|family| !font_family_installed(family))
}

/// The collection `family` has to be requested from. `None` means the system
/// collection. Pass the result to every `CreateTextFormat` call that uses a name
/// from [`dwrite_ui_family`] or [`dwrite_ui_family_for_weight`].
pub fn collection_for(family: &str) -> Option<IDWriteFontCollection> {
    match selection()? {
        SelectedFamily::Installed(_) => None,
        SelectedFamily::Downloaded(font) => font.collection_for(family),
    }
}

/// Part of the key of every text format cached by family name. A repaired file
/// changes the faces behind an unchanged name, and only this number tells the two
/// apart. Zero while the family comes from the system collection.
pub fn font_revision() -> u64 {
    revision_of(selection().as_ref())
}

fn revision_of(selected: Option<&SelectedFamily>) -> u64 {
    match selected {
        Some(SelectedFamily::Downloaded(font)) => font.revision,
        Some(SelectedFamily::Installed(_)) | None => 0,
    }
}

/// The app's default UI family. Inter is bundled (four weights) so every machine
/// renders the same typography; this is used by both dock DComp text and GPUI.
pub fn native_ui_face() -> &'static str {
    INTER_FAMILY
}

/// The font Windows itself uses for menus, e.g. `"Segoe UI"` on Windows 10/11.
/// Kept for the OS-font setting/label and as the final GDI fallback.
pub fn system_menu_face() -> &'static str {
    NATIVE_FACE.get_or_init(|| {
        let mut metrics: NONCLIENTMETRICSW = unsafe { std::mem::zeroed() };
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
                0,
            )
        };
        if ok != 0 {
            let face = &metrics.lfMenuFont.lfFaceName;
            let end = face
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(face.len());
            let name = String::from_utf16_lossy(&face[..end]);
            if !name.is_empty() {
                return name;
            }
        }
        "Segoe UI".to_owned()
    })
}

/// Every font family installed on this Windows installation, alphabetically sorted.
/// Read once from the DirectWrite system font collection and cached for the process.
pub fn installed_fonts() -> &'static [String] {
    INSTALLED_FONTS.get_or_init(|| {
        let mut families = with_system_collection(|collection| {
            let mut families = Vec::new();
            for index in 0..unsafe { collection.GetFontFamilyCount() } {
                if let Some(name) = unsafe { family_name(collection, index) } {
                    families.push(name);
                }
            }
            families
        })
        .unwrap_or_default();
        families.sort_by_key(|name| name.to_lowercase());
        families.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if families.is_empty() {
            families.push(system_menu_face().to_owned());
        }
        families
    })
}

unsafe fn system_collection(
    factory: &IDWriteFactory,
) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteFontCollection> {
    let mut collection = None;
    unsafe {
        factory
            .GetSystemFontCollection(&mut collection, false)
            .ok()?;
    }
    collection
}

unsafe fn family_name(
    collection: &windows::Win32::Graphics::DirectWrite::IDWriteFontCollection,
    index: u32,
) -> Option<String> {
    unsafe {
        let family = collection.GetFontFamily(index).ok()?;
        let names = family.GetFamilyNames().ok()?;
        let locale = HSTRING::from(opentaskbar_core::i18n::language());
        let mut found = 0u32;
        let mut exists = BOOL(0);
        let _ = names.FindLocaleName(
            windows::core::PCWSTR::from_raw(locale.as_ptr()),
            &mut found,
            &mut exists,
        );
        let chosen = if exists.as_bool() { found } else { 0 };
        let length = names.GetStringLength(chosen).ok()? as usize;
        let mut buffer = vec![0u16; length + 1];
        names.GetString(chosen, &mut buffer).ok()?;
        let name = String::from_utf16_lossy(&buffer[..length]);
        (!name.is_empty()).then_some(name)
    }
}

/// Explicit Windows script fallback family list ordered for the active UI
/// language so Arabic, Indic, Sinhala, Tamil, CJK, and Korean text never rely
/// solely on implicit system fallback (UF-001).
pub fn script_fallback_families() -> &'static [&'static str] {
    let tag = opentaskbar_core::i18n::language();
    if tag.eq_ignore_ascii_case("ja-JP") {
        &[
            "Segoe UI",
            "Yu Gothic UI",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Malgun Gothic",
            "Nirmala UI",
            "Segoe UI Emoji",
            "Segoe UI Symbol",
        ]
    } else if tag.eq_ignore_ascii_case("zh-TW") || tag.eq_ignore_ascii_case("yue-Hant-HK") {
        &[
            "Segoe UI",
            "Microsoft JhengHei UI",
            "Microsoft YaHei UI",
            "Yu Gothic UI",
            "Malgun Gothic",
            "Nirmala UI",
            "Segoe UI Emoji",
            "Segoe UI Symbol",
        ]
    } else if tag.eq_ignore_ascii_case("zh-CN") {
        &[
            "Segoe UI",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Yu Gothic UI",
            "Malgun Gothic",
            "Nirmala UI",
            "Segoe UI Emoji",
            "Segoe UI Symbol",
        ]
    } else if tag.eq_ignore_ascii_case("ko-KR") {
        &[
            "Segoe UI",
            "Malgun Gothic",
            "Yu Gothic UI",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Nirmala UI",
            "Segoe UI Emoji",
            "Segoe UI Symbol",
        ]
    } else {
        &[
            "Segoe UI",
            "Nirmala UI",
            "Yu Gothic UI",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Malgun Gothic",
            "Segoe UI Emoji",
            "Segoe UI Symbol",
        ]
    }
}

/// Comma-separated family list for CSS/GPUI style fallback chains.
pub fn ui_family_list() -> String {
    family_list_with(&selected_family().unwrap_or_else(|| native_ui_face().to_owned()))
}

/// Explicit GPUI fallback list for the active UI language (UF-001).
#[cfg(feature = "gpui")]
pub fn gpui_font_fallbacks() -> gpui::FontFallbacks {
    gpui::FontFallbacks::from_fonts(
        script_fallback_families()
            .iter()
            .map(|&name| name.to_owned())
            .collect(),
    )
}

/// Single verified installed font family name for DirectWrite `CreateTextFormat`.
///
/// DirectWrite does not parse CSS comma-separated fallback lists: passing
/// `"Inter, Segoe UI, ..."` causes `CreateTextFormat` to look up a literal family
/// containing commas and silently fall back. Instead, return the user's selected
/// installed family (if set), else `"Inter"` when present in
/// `IDWriteFactory::GetSystemFontCollection`, else [`system_menu_face()`].
/// A downloaded family lives in its own collection, see [`collection_for`].
pub fn dwrite_ui_family() -> String {
    resolved_family(400).into_owned()
}

/// [`dwrite_ui_family`] resolved for a specific weight.
///
/// The bundled Inter statics split their legacy family names by weight:
/// Regular/Bold register as `Inter`, but Medium is `Inter Medium` (500)
/// and SemiBold is `Inter SemiBold` (600). Where the system collection
/// groups faces by legacy family (notably Windows 10), requesting weight
/// 500 under plain `Inter` finds no face and DirectWrite's fallback
/// renders symbol-like glyphs (issue #424), while 400/600 still resolve.
/// Map those weights to their legacy family names when installed.
pub fn dwrite_ui_family_for_weight(weight: u16) -> String {
    resolved_family(weight).into_owned()
}

/// The installed collection is immutable. Names resolved without a user
/// selection are kept in process-lifetime `OnceLock`s so repeated text-format
/// lookups borrow instead of scanning and copying family names.
pub(crate) fn resolved_family(weight: u16) -> Cow<'static, str> {
    static DEFAULT: OnceLock<String> = OnceLock::new();
    static MEDIUM: OnceLock<Option<String>> = OnceLock::new();
    static SEMIBOLD: OnceLock<Option<String>> = OnceLock::new();
    let base = match selection() {
        Some(SelectedFamily::Downloaded(font)) => {
            return Cow::Owned(font.name_for(weight).to_owned());
        }
        Some(SelectedFamily::Installed(family)) => Cow::Owned(family),
        None => Cow::Borrowed(
            DEFAULT
                .get_or_init(|| {
                    installed_family(INTER_FAMILY).unwrap_or_else(|| system_menu_face().to_owned())
                })
                .as_str(),
        ),
    };
    if !base.eq_ignore_ascii_case(INTER_FAMILY) {
        return base;
    }
    let legacy = match weight {
        500 => MEDIUM.get_or_init(|| installed_family("Inter Medium")),
        600 => SEMIBOLD.get_or_init(|| installed_family("Inter SemiBold")),
        _ => return base,
    };
    match legacy {
        Some(family) => Cow::Borrowed(family.as_str()),
        None => base,
    }
}

fn family_list_with(primary: &str) -> String {
    let mut families = vec![primary.to_owned()];
    for fallback in [system_menu_face()]
        .into_iter()
        .chain(script_fallback_families().iter().copied())
    {
        if !families
            .iter()
            .any(|family| family.eq_ignore_ascii_case(fallback))
        {
            families.push(fallback.to_owned());
        }
    }
    families.join(", ")
}

/// Pushes persisted font settings into the process-wide render state.
pub fn apply_settings(settings: &DockSettings) {
    ensure_inter_fonts();
    set_selected_family(&settings.ui_font_family);
    set_font_size(settings.ui_font_size);
}

/// Isolated preview variant of [`apply_settings`]: disables bundled TTF disk
/// installs for the process and updates only in-memory font selection and size.
pub fn apply_settings_isolated(settings: &DockSettings) {
    #[cfg(windows)]
    FONT_INSTALL_DISABLED.store(true, Ordering::Release);
    set_selected_family(&settings.ui_font_family);
    set_font_size(settings.ui_font_size);
}

/// Font references this process added to the session-wide font table.
///
/// `AddFontResourceW` registers a font for the whole session, so the entries
/// outlive the process unless they are removed. Keeping the paths lets
/// [`release_inter_fonts`] remove exactly the references this process owns,
/// once, even after a partial initialization.
#[cfg(windows)]
struct FontRegistry {
    paths: std::sync::Mutex<Vec<std::path::PathBuf>>,
}

#[cfg(windows)]
impl FontRegistry {
    const fn new() -> Self {
        Self {
            paths: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn record(&self, path: std::path::PathBuf) {
        let mut paths = match self.paths.lock() {
            Ok(paths) => paths,
            Err(poisoned) => poisoned.into_inner(),
        };
        paths.push(path);
    }

    /// Drains the recorded paths; a second call returns nothing.
    fn take(&self) -> Vec<std::path::PathBuf> {
        let mut paths = match self.paths.lock() {
            Ok(paths) => paths,
            Err(poisoned) => poisoned.into_inner(),
        };
        std::mem::take(&mut *paths)
    }
}

#[cfg(windows)]
static REGISTERED_FONTS: FontRegistry = FontRegistry::new();
#[cfg(windows)]
static FONT_INSTALL_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Makes the bundled Inter faces available to Win32/DirectWrite text (dock DComp,
/// flyouts and menus). GPUI registers the same bytes through `load_bundled_fonts`.
///
/// Every successful registration is recorded so [`release_inter_fonts`] can
/// balance it; one face failing to load does not stop the others.
#[cfg(windows)]
pub fn ensure_inter_fonts() {
    use std::sync::Once;
    if FONT_INSTALL_DISABLED.load(Ordering::Acquire) {
        return;
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;
        let Ok(directory) = std::env::var("LOCALAPPDATA") else {
            return;
        };
        let directory = std::path::Path::new(&directory)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts");
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        for (file, bytes) in bundled_font_files() {
            let path = directory.join(file);
            if !path.exists() && std::fs::write(&path, bytes).is_err() {
                continue;
            }
            let wide: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(Some(0))
                .collect();
            if unsafe { AddFontResourceW(wide.as_ptr()) } > 0 {
                REGISTERED_FONTS.record(path);
            }
        }
    });
}

/// Removes the font references this process added to the session font table.
///
/// Idempotent. Called on every normal exit path (dock, Settings, app group
/// editor, updater handoff); a forced termination can still skip it, and the
/// remaining references then last until sign-out, as before this fix.
#[cfg(windows)]
pub fn release_inter_fonts() {
    use windows_sys::Win32::Graphics::Gdi::RemoveFontResourceW;
    for path in REGISTERED_FONTS.take() {
        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        unsafe {
            RemoveFontResourceW(wide.as_ptr());
        }
    }
}

#[cfg(not(windows))]
pub fn ensure_inter_fonts() {}

#[cfg(not(windows))]
pub fn release_inter_fonts() {}

fn bundled_font_files() -> [(&'static str, &'static [u8]); 4] {
    [
        ("Inter-Regular.ttf", FONT_REGULAR),
        ("Inter-Medium.ttf", FONT_MEDIUM),
        ("Inter-SemiBold.ttf", FONT_SEMIBOLD),
        ("Inter-Bold.ttf", FONT_BOLD),
    ]
}

/// BCP 47 culture passed to DirectWrite so locale-specific glyph selection works.
pub fn ui_locale() -> String {
    opentaskbar_core::i18n::language().to_owned()
}

pub fn set_font_size(size: f32) {
    FONT_SIZE_CENTI.store((size.clamp(9.0, 24.0) * 100.0) as u32, Ordering::Release);
}

/// Serializes tests that mutate the process-global font size.
#[cfg(any(test, feature = "testing"))]
pub fn lock_font_size() -> std::sync::MutexGuard<'static, ()> {
    static FONT_SIZE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    FONT_SIZE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn font_size() -> f32 {
    FONT_SIZE_CENTI.load(Ordering::Acquire) as f32 / 100.0
}

/// Scales a design base size (authored for 13 px) by the user's font size choice.
pub fn scaled_size(base: f32) -> f32 {
    base * font_size() / DEFAULT_FONT_SIZE
}

pub fn scaled_role_size(role: TypeRole) -> f32 {
    scaled_size(role.spec().size_dip)
}

pub fn scaled_role_line_height(role: TypeRole) -> f32 {
    scaled_size(role.spec().line_dip)
}

/// DirectWrite weight for the same semantic role used by Settings.
pub fn dwrite_role_weight(
    role: TypeRole,
) -> windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT {
    windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT(i32::from(role.spec().weight))
}

#[cfg(feature = "gpui")]
pub fn gpui_role_weight(role: TypeRole) -> gpui::FontWeight {
    gpui::FontWeight(f32::from(role.spec().weight))
}

/// Request tabular figures for numeric roles. Font fallback remains controlled by the renderer.
#[cfg(feature = "gpui")]
pub fn gpui_role_features(role: TypeRole) -> gpui::FontFeatures {
    if role.tabular_figures() {
        static TABULAR: OnceLock<gpui::FontFeatures> = OnceLock::new();
        TABULAR
            .get_or_init(|| gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
            .clone()
    } else {
        gpui::FontFeatures::default()
    }
}

/// Minimum control height in logical DIPs so text scaled to the user's font size (9..=24 DIP)
/// never clips inside fixed-height controls.
pub fn control_min_height(base_height: f32, text_base_size: f32, vertical_inset: f32) -> f32 {
    let line_h = (scaled_size(text_base_size) * 1.35).ceil();
    base_height.max(line_h + vertical_inset.max(0.0) * 2.0)
}

#[cfg(test)]
mod downloaded_tests;
#[cfg(test)]
mod tests;

// ---- Bundled assets ----
#[cfg(feature = "gpui")]
use gpui::{App, AssetSource, SharedString};

/// Inter family name exposed to GPUI styles.
pub const INTER_FAMILY: &str = "Inter";

pub const FONT_REGULAR: &[u8] =
    include_bytes!(concat!(crate::resource!("fonts/Inter-Regular.ttf")));
pub const FONT_MEDIUM: &[u8] = include_bytes!(concat!(crate::resource!("fonts/Inter-Medium.ttf")));
pub const FONT_SEMIBOLD: &[u8] =
    include_bytes!(concat!(crate::resource!("fonts/Inter-SemiBold.ttf")));
pub const FONT_BOLD: &[u8] = include_bytes!(concat!(crate::resource!("fonts/Inter-Bold.ttf")));

/// All four embedded font weights, in ascending weight order: Regular/Medium/SemiBold/Bold.
pub const INTER_WEIGHTS: [u16; 4] = [400, 500, 600, 700];

/// All four embedded font weights, in ascending weight order.
pub fn bundled_fonts() -> [&'static [u8]; 4] {
    [FONT_REGULAR, FONT_MEDIUM, FONT_SEMIBOLD, FONT_BOLD]
}

/// Asset path for one of the four Inter weights (GPUI picks the nearest face).
pub fn inter_font_file(weight: u16) -> Option<&'static str> {
    match weight {
        400 => Some("fonts/Inter-Regular.ttf"),
        500 => Some("fonts/Inter-Medium.ttf"),
        600 => Some("fonts/Inter-SemiBold.ttf"),
        700 => Some("fonts/Inter-Bold.ttf"),
        _ => None,
    }
}

/// Family name to pass to GPUI `font_family()` for any of the four weights.
pub fn inter_family_for_weight(weight: u16) -> &'static str {
    debug_assert!(INTER_WEIGHTS.contains(&weight), "unsupported Inter weight");
    INTER_FAMILY
}

/// Registers Inter with GPUI. Call once from app startup before creating windows.
#[cfg(feature = "gpui")]
pub fn load_bundled_fonts(cx: &mut App) -> gpui::Result<()> {
    let fonts = bundled_fonts().into_iter().map(Cow::Borrowed).collect();
    cx.text_system().add_fonts(fonts)
}

/// Makes the selected downloaded family available to GPUI. Does nothing for other
/// selections and for files this app already added; GPUI cannot remove a font, so
/// adding the same files twice would only cost memory.
#[cfg(feature = "gpui")]
pub fn load_downloaded_font(cx: &mut App) -> gpui::Result<()> {
    #[derive(Default)]
    struct AddedFonts(Vec<Arc<DownloadedFamily>>);
    impl gpui::Global for AddedFonts {}

    let Some(SelectedFamily::Downloaded(font)) = selection() else {
        return Ok(());
    };
    if cx
        .default_global::<AddedFonts>()
        .0
        .iter()
        .any(|added| added.same_files(&font))
    {
        return Ok(());
    }
    let store = opentaskbar_core::google_fonts::store_dir();
    let faces: Vec<Cow<'static, [u8]>> =
        opentaskbar_core::google_fonts::read_family(&store, font.family)
            .map(|stored| stored.faces)
            .unwrap_or_default()
            .into_iter()
            .map(|face| Cow::Owned(face.bytes))
            .collect();
    cx.text_system().add_fonts(faces)?;
    cx.default_global::<AddedFonts>().0.push(font);
    Ok(())
}

/// Family name for GPUI styles. A catalog family without usable files renders
/// with the bundled default until it has been downloaded.
#[cfg(feature = "gpui")]
pub fn gpui_ui_family(requested: &str) -> SharedString {
    let requested = requested.trim();
    if requested.is_empty() {
        return INTER_FAMILY.into();
    }
    let catalog = opentaskbar_core::google_fonts::catalog_family(requested);
    match (selection(), catalog) {
        (Some(selected), _) if selected.name().eq_ignore_ascii_case(requested) => {
            selected.name().to_owned().into()
        }
        (_, Some(_)) => INTER_FAMILY.into(),
        _ => requested.to_owned().into(),
    }
}

pub const FLAG_LOCALES: [&str; 25] = [
    "ar",
    "bg-BG",
    "de-DE",
    "en-US",
    "es-ES",
    "fr-FR",
    "hi-IN",
    "id-ID",
    "it-IT",
    "ja-JP",
    "ko-KR",
    "nl-NL",
    "pl-PL",
    "pt-BR",
    "ru-RU",
    "si-LK",
    "sr-Cyrl-RS",
    "sr-Latn-RS",
    "sv-SE",
    "ta-LK",
    "tr-TR",
    "uk-UA",
    "yue-Hant-HK",
    "zh-CN",
    "zh-TW",
];

/// Looks up an embedded flag by locale name (e.g. `tr-TR`). Case-insensitive.
pub fn flag_bytes(locale: &str) -> Option<&'static [u8]> {
    let wanted = format!("flags/{locale}.png");
    EMBEDDED_ASSETS
        .iter()
        .find(|(path, _)| path.eq_ignore_ascii_case(&wanted))
        .map(|(_, bytes)| *bytes)
}

pub fn flag_path(locale: &str) -> String {
    format!("flags/{locale}.png")
}

pub const BUNDLED_THEME_IDS: [&str; 12] = [
    "ayu",
    "catppuccin",
    "dracula",
    "everforest",
    "gruvbox",
    "kanagawa",
    "nord",
    "one-dark",
    "prism",
    "rose-pine",
    "solarized",
    "tokyo-night",
];

macro_rules! embedded_assets {
    ($(($key:literal, $source:literal)),+ $(,)?) => {
        &[$(($key, include_bytes!(concat!(crate::resource!($source))))),+]
    };
}

/// Single source of truth for every embedded file: GPUI path → bytes. Lookups,
/// listings and asset-source loading all derive from this table.
pub static EMBEDDED_ASSETS: &[(&str, &[u8])] = embedded_assets![
    ("fonts/Inter-Regular.ttf", "fonts/Inter-Regular.ttf"),
    ("fonts/Inter-Medium.ttf", "fonts/Inter-Medium.ttf"),
    ("fonts/Inter-SemiBold.ttf", "fonts/Inter-SemiBold.ttf"),
    ("fonts/Inter-Bold.ttf", "fonts/Inter-Bold.ttf"),
    ("fonts/LICENSE.txt", "fonts/LICENSE.txt"),
    ("flags/de-DE.png", "assets/flags/de-DE.png"),
    ("flags/en-US.png", "assets/flags/en-US.png"),
    ("flags/es-ES.png", "assets/flags/es-ES.png"),
    ("flags/fr-FR.png", "assets/flags/fr-FR.png"),
    ("flags/it-IT.png", "assets/flags/it-IT.png"),
    ("flags/ja-JP.png", "assets/flags/ja-JP.png"),
    ("flags/ko-KR.png", "assets/flags/ko-KR.png"),
    ("flags/nl-NL.png", "assets/flags/nl-NL.png"),
    ("flags/pl-PL.png", "assets/flags/pl-PL.png"),
    ("flags/pt-BR.png", "assets/flags/pt-BR.png"),
    ("flags/ru-RU.png", "assets/flags/ru-RU.png"),
    ("flags/tr-TR.png", "assets/flags/tr-TR.png"),
    ("flags/th-TH.png", "assets/flags/th-TH.png"),
    ("flags/uk-UA.png", "assets/flags/uk-UA.png"),
    ("flags/vi-VN.png", "assets/flags/vi-VN.png"),
    ("flags/zh-CN.png", "assets/flags/zh-CN.png"),
    ("flags/zh-TW.png", "assets/flags/TW.png"),
    // Language entries added after the original catalog set reuse the country
    // artwork already embedded for the city/country pickers.
    ("flags/ar.png", "assets/flags/SA.png"),
    ("flags/bg-BG.png", "assets/flags/BG.png"),
    ("flags/hi-IN.png", "assets/flags/IN.png"),
    ("flags/id-ID.png", "assets/flags/ID.png"),
    ("flags/si-LK.png", "assets/flags/LK.png"),
    ("flags/sr-Cyrl-RS.png", "assets/flags/RS.png"),
    ("flags/sr-Latn-RS.png", "assets/flags/RS.png"),
    ("flags/sv-SE.png", "assets/flags/SE.png"),
    ("flags/ta-LK.png", "assets/flags/LK.png"),
    ("flags/yue-Hant-HK.png", "assets/flags/HK.png"),
    ("flags/TR.png", "assets/flags/TR.png"),
    ("flags/AF.png", "assets/flags/AF.png"),
    ("flags/AX.png", "assets/flags/AX.png"),
    ("flags/AL.png", "assets/flags/AL.png"),
    ("flags/DZ.png", "assets/flags/DZ.png"),
    ("flags/AS.png", "assets/flags/AS.png"),
    ("flags/AD.png", "assets/flags/AD.png"),
    ("flags/AO.png", "assets/flags/AO.png"),
    ("flags/AI.png", "assets/flags/AI.png"),
    ("flags/AQ.png", "assets/flags/AQ.png"),
    ("flags/AG.png", "assets/flags/AG.png"),
    ("flags/AR.png", "assets/flags/AR.png"),
    ("flags/AM.png", "assets/flags/AM.png"),
    ("flags/AW.png", "assets/flags/AW.png"),
    ("flags/AU.png", "assets/flags/AU.png"),
    ("flags/AT.png", "assets/flags/AT.png"),
    ("flags/AZ.png", "assets/flags/AZ.png"),
    ("flags/BS.png", "assets/flags/BS.png"),
    ("flags/BH.png", "assets/flags/BH.png"),
    ("flags/BD.png", "assets/flags/BD.png"),
    ("flags/BB.png", "assets/flags/BB.png"),
    ("flags/BY.png", "assets/flags/BY.png"),
    ("flags/BE.png", "assets/flags/BE.png"),
    ("flags/BZ.png", "assets/flags/BZ.png"),
    ("flags/BJ.png", "assets/flags/BJ.png"),
    ("flags/BM.png", "assets/flags/BM.png"),
    ("flags/BT.png", "assets/flags/BT.png"),
    ("flags/BO.png", "assets/flags/BO.png"),
    ("flags/BQ.png", "assets/flags/BQ.png"),
    ("flags/BA.png", "assets/flags/BA.png"),
    ("flags/BW.png", "assets/flags/BW.png"),
    ("flags/BV.png", "assets/flags/BV.png"),
    ("flags/BR.png", "assets/flags/BR.png"),
    ("flags/IO.png", "assets/flags/IO.png"),
    ("flags/BN.png", "assets/flags/BN.png"),
    ("flags/BG.png", "assets/flags/BG.png"),
    ("flags/BF.png", "assets/flags/BF.png"),
    ("flags/BI.png", "assets/flags/BI.png"),
    ("flags/CV.png", "assets/flags/CV.png"),
    ("flags/KH.png", "assets/flags/KH.png"),
    ("flags/CM.png", "assets/flags/CM.png"),
    ("flags/CA.png", "assets/flags/CA.png"),
    ("flags/KY.png", "assets/flags/KY.png"),
    ("flags/CF.png", "assets/flags/CF.png"),
    ("flags/TD.png", "assets/flags/TD.png"),
    ("flags/CL.png", "assets/flags/CL.png"),
    ("flags/CN.png", "assets/flags/CN.png"),
    ("flags/CX.png", "assets/flags/CX.png"),
    ("flags/CC.png", "assets/flags/CC.png"),
    ("flags/CO.png", "assets/flags/CO.png"),
    ("flags/KM.png", "assets/flags/KM.png"),
    ("flags/CG.png", "assets/flags/CG.png"),
    ("flags/CD.png", "assets/flags/CD.png"),
    ("flags/CK.png", "assets/flags/CK.png"),
    ("flags/CR.png", "assets/flags/CR.png"),
    ("flags/CI.png", "assets/flags/CI.png"),
    ("flags/HR.png", "assets/flags/HR.png"),
    ("flags/CU.png", "assets/flags/CU.png"),
    ("flags/CW.png", "assets/flags/CW.png"),
    ("flags/CY.png", "assets/flags/CY.png"),
    ("flags/CZ.png", "assets/flags/CZ.png"),
    ("flags/DK.png", "assets/flags/DK.png"),
    ("flags/DJ.png", "assets/flags/DJ.png"),
    ("flags/DM.png", "assets/flags/DM.png"),
    ("flags/DO.png", "assets/flags/DO.png"),
    ("flags/EC.png", "assets/flags/EC.png"),
    ("flags/EG.png", "assets/flags/EG.png"),
    ("flags/SV.png", "assets/flags/SV.png"),
    ("flags/GQ.png", "assets/flags/GQ.png"),
    ("flags/ER.png", "assets/flags/ER.png"),
    ("flags/EE.png", "assets/flags/EE.png"),
    ("flags/SZ.png", "assets/flags/SZ.png"),
    ("flags/ET.png", "assets/flags/ET.png"),
    ("flags/FK.png", "assets/flags/FK.png"),
    ("flags/FO.png", "assets/flags/FO.png"),
    ("flags/FJ.png", "assets/flags/FJ.png"),
    ("flags/FI.png", "assets/flags/FI.png"),
    ("flags/FR.png", "assets/flags/FR.png"),
    ("flags/GF.png", "assets/flags/GF.png"),
    ("flags/PF.png", "assets/flags/PF.png"),
    ("flags/TF.png", "assets/flags/TF.png"),
    ("flags/GA.png", "assets/flags/GA.png"),
    ("flags/GM.png", "assets/flags/GM.png"),
    ("flags/GE.png", "assets/flags/GE.png"),
    ("flags/DE.png", "assets/flags/DE.png"),
    ("flags/GH.png", "assets/flags/GH.png"),
    ("flags/GI.png", "assets/flags/GI.png"),
    ("flags/GR.png", "assets/flags/GR.png"),
    ("flags/GL.png", "assets/flags/GL.png"),
    ("flags/GD.png", "assets/flags/GD.png"),
    ("flags/GP.png", "assets/flags/GP.png"),
    ("flags/GU.png", "assets/flags/GU.png"),
    ("flags/GT.png", "assets/flags/GT.png"),
    ("flags/GG.png", "assets/flags/GG.png"),
    ("flags/GN.png", "assets/flags/GN.png"),
    ("flags/GW.png", "assets/flags/GW.png"),
    ("flags/GY.png", "assets/flags/GY.png"),
    ("flags/HT.png", "assets/flags/HT.png"),
    ("flags/HM.png", "assets/flags/HM.png"),
    ("flags/VA.png", "assets/flags/VA.png"),
    ("flags/HN.png", "assets/flags/HN.png"),
    ("flags/HK.png", "assets/flags/HK.png"),
    ("flags/HU.png", "assets/flags/HU.png"),
    ("flags/IS.png", "assets/flags/IS.png"),
    ("flags/IN.png", "assets/flags/IN.png"),
    ("flags/ID.png", "assets/flags/ID.png"),
    ("flags/IR.png", "assets/flags/IR.png"),
    ("flags/IQ.png", "assets/flags/IQ.png"),
    ("flags/IE.png", "assets/flags/IE.png"),
    ("flags/IM.png", "assets/flags/IM.png"),
    ("flags/IL.png", "assets/flags/IL.png"),
    ("flags/IT.png", "assets/flags/IT.png"),
    ("flags/JM.png", "assets/flags/JM.png"),
    ("flags/JP.png", "assets/flags/JP.png"),
    ("flags/JE.png", "assets/flags/JE.png"),
    ("flags/JO.png", "assets/flags/JO.png"),
    ("flags/KZ.png", "assets/flags/KZ.png"),
    ("flags/KE.png", "assets/flags/KE.png"),
    ("flags/KI.png", "assets/flags/KI.png"),
    ("flags/KP.png", "assets/flags/KP.png"),
    ("flags/KR.png", "assets/flags/KR.png"),
    ("flags/KW.png", "assets/flags/KW.png"),
    ("flags/KG.png", "assets/flags/KG.png"),
    ("flags/LA.png", "assets/flags/LA.png"),
    ("flags/LV.png", "assets/flags/LV.png"),
    ("flags/LB.png", "assets/flags/LB.png"),
    ("flags/LS.png", "assets/flags/LS.png"),
    ("flags/LR.png", "assets/flags/LR.png"),
    ("flags/LY.png", "assets/flags/LY.png"),
    ("flags/LI.png", "assets/flags/LI.png"),
    ("flags/LT.png", "assets/flags/LT.png"),
    ("flags/LU.png", "assets/flags/LU.png"),
    ("flags/MO.png", "assets/flags/MO.png"),
    ("flags/MG.png", "assets/flags/MG.png"),
    ("flags/MW.png", "assets/flags/MW.png"),
    ("flags/MY.png", "assets/flags/MY.png"),
    ("flags/MV.png", "assets/flags/MV.png"),
    ("flags/ML.png", "assets/flags/ML.png"),
    ("flags/MT.png", "assets/flags/MT.png"),
    ("flags/MH.png", "assets/flags/MH.png"),
    ("flags/MQ.png", "assets/flags/MQ.png"),
    ("flags/MR.png", "assets/flags/MR.png"),
    ("flags/MU.png", "assets/flags/MU.png"),
    ("flags/YT.png", "assets/flags/YT.png"),
    ("flags/MX.png", "assets/flags/MX.png"),
    ("flags/FM.png", "assets/flags/FM.png"),
    ("flags/MD.png", "assets/flags/MD.png"),
    ("flags/MC.png", "assets/flags/MC.png"),
    ("flags/MN.png", "assets/flags/MN.png"),
    ("flags/ME.png", "assets/flags/ME.png"),
    ("flags/MS.png", "assets/flags/MS.png"),
    ("flags/MA.png", "assets/flags/MA.png"),
    ("flags/MZ.png", "assets/flags/MZ.png"),
    ("flags/MM.png", "assets/flags/MM.png"),
    ("flags/NA.png", "assets/flags/NA.png"),
    ("flags/NR.png", "assets/flags/NR.png"),
    ("flags/NP.png", "assets/flags/NP.png"),
    ("flags/NL.png", "assets/flags/NL.png"),
    ("flags/NC.png", "assets/flags/NC.png"),
    ("flags/NZ.png", "assets/flags/NZ.png"),
    ("flags/NI.png", "assets/flags/NI.png"),
    ("flags/NE.png", "assets/flags/NE.png"),
    ("flags/NG.png", "assets/flags/NG.png"),
    ("flags/NU.png", "assets/flags/NU.png"),
    ("flags/NF.png", "assets/flags/NF.png"),
    ("flags/MK.png", "assets/flags/MK.png"),
    ("flags/MP.png", "assets/flags/MP.png"),
    ("flags/NO.png", "assets/flags/NO.png"),
    ("flags/OM.png", "assets/flags/OM.png"),
    ("flags/PK.png", "assets/flags/PK.png"),
    ("flags/PW.png", "assets/flags/PW.png"),
    ("flags/PS.png", "assets/flags/PS.png"),
    ("flags/PA.png", "assets/flags/PA.png"),
    ("flags/PG.png", "assets/flags/PG.png"),
    ("flags/PY.png", "assets/flags/PY.png"),
    ("flags/PE.png", "assets/flags/PE.png"),
    ("flags/PH.png", "assets/flags/PH.png"),
    ("flags/PN.png", "assets/flags/PN.png"),
    ("flags/PL.png", "assets/flags/PL.png"),
    ("flags/PT.png", "assets/flags/PT.png"),
    ("flags/PR.png", "assets/flags/PR.png"),
    ("flags/QA.png", "assets/flags/QA.png"),
    ("flags/RE.png", "assets/flags/RE.png"),
    ("flags/RO.png", "assets/flags/RO.png"),
    ("flags/RU.png", "assets/flags/RU.png"),
    ("flags/RW.png", "assets/flags/RW.png"),
    ("flags/BL.png", "assets/flags/BL.png"),
    ("flags/SH.png", "assets/flags/SH.png"),
    ("flags/KN.png", "assets/flags/KN.png"),
    ("flags/LC.png", "assets/flags/LC.png"),
    ("flags/MF.png", "assets/flags/MF.png"),
    ("flags/PM.png", "assets/flags/PM.png"),
    ("flags/VC.png", "assets/flags/VC.png"),
    ("flags/WS.png", "assets/flags/WS.png"),
    ("flags/SM.png", "assets/flags/SM.png"),
    ("flags/ST.png", "assets/flags/ST.png"),
    ("flags/SA.png", "assets/flags/SA.png"),
    ("flags/SN.png", "assets/flags/SN.png"),
    ("flags/RS.png", "assets/flags/RS.png"),
    ("flags/SC.png", "assets/flags/SC.png"),
    ("flags/SL.png", "assets/flags/SL.png"),
    ("flags/SG.png", "assets/flags/SG.png"),
    ("flags/SX.png", "assets/flags/SX.png"),
    ("flags/SK.png", "assets/flags/SK.png"),
    ("flags/SI.png", "assets/flags/SI.png"),
    ("flags/SB.png", "assets/flags/SB.png"),
    ("flags/SO.png", "assets/flags/SO.png"),
    ("flags/ZA.png", "assets/flags/ZA.png"),
    ("flags/GS.png", "assets/flags/GS.png"),
    ("flags/SS.png", "assets/flags/SS.png"),
    ("flags/ES.png", "assets/flags/ES.png"),
    ("flags/LK.png", "assets/flags/LK.png"),
    ("flags/SD.png", "assets/flags/SD.png"),
    ("flags/SR.png", "assets/flags/SR.png"),
    ("flags/SJ.png", "assets/flags/SJ.png"),
    ("flags/SE.png", "assets/flags/SE.png"),
    ("flags/CH.png", "assets/flags/CH.png"),
    ("flags/SY.png", "assets/flags/SY.png"),
    ("flags/TW.png", "assets/flags/TW.png"),
    ("flags/TJ.png", "assets/flags/TJ.png"),
    ("flags/TZ.png", "assets/flags/TZ.png"),
    ("flags/TH.png", "assets/flags/TH.png"),
    ("flags/TL.png", "assets/flags/TL.png"),
    ("flags/TG.png", "assets/flags/TG.png"),
    ("flags/TK.png", "assets/flags/TK.png"),
    ("flags/TO.png", "assets/flags/TO.png"),
    ("flags/TT.png", "assets/flags/TT.png"),
    ("flags/TN.png", "assets/flags/TN.png"),
    ("flags/TM.png", "assets/flags/TM.png"),
    ("flags/TC.png", "assets/flags/TC.png"),
    ("flags/TV.png", "assets/flags/TV.png"),
    ("flags/UG.png", "assets/flags/UG.png"),
    ("flags/UA.png", "assets/flags/UA.png"),
    ("flags/AE.png", "assets/flags/AE.png"),
    ("flags/GB.png", "assets/flags/GB.png"),
    ("flags/US.png", "assets/flags/US.png"),
    ("flags/UM.png", "assets/flags/UM.png"),
    ("flags/UY.png", "assets/flags/UY.png"),
    ("flags/UZ.png", "assets/flags/UZ.png"),
    ("flags/VU.png", "assets/flags/VU.png"),
    ("flags/VE.png", "assets/flags/VE.png"),
    ("flags/VN.png", "assets/flags/VN.png"),
    ("flags/VG.png", "assets/flags/VG.png"),
    ("flags/VI.png", "assets/flags/VI.png"),
    ("flags/WF.png", "assets/flags/WF.png"),
    ("flags/EH.png", "assets/flags/EH.png"),
    ("flags/YE.png", "assets/flags/YE.png"),
    ("flags/ZM.png", "assets/flags/ZM.png"),
    ("flags/ZW.png", "assets/flags/ZW.png"),
    (
        "themes/catppuccin/theme.json",
        "themes/catppuccin/theme.json"
    ),
    (
        "themes/catppuccin/widgets/pack.json",
        "themes/catppuccin/widgets/pack.json"
    ),
    ("themes/ayu/theme.json", "themes/ayu/theme.json"),
    (
        "themes/ayu/widgets/pack.json",
        "themes/ayu/widgets/pack.json"
    ),
    ("themes/dracula/theme.json", "themes/dracula/theme.json"),
    (
        "themes/dracula/widgets/pack.json",
        "themes/dracula/widgets/pack.json"
    ),
    (
        "themes/everforest/theme.json",
        "themes/everforest/theme.json"
    ),
    (
        "themes/everforest/widgets/pack.json",
        "themes/everforest/widgets/pack.json"
    ),
    ("themes/gruvbox/theme.json", "themes/gruvbox/theme.json"),
    (
        "themes/gruvbox/widgets/pack.json",
        "themes/gruvbox/widgets/pack.json"
    ),
    ("themes/kanagawa/theme.json", "themes/kanagawa/theme.json"),
    (
        "themes/kanagawa/widgets/pack.json",
        "themes/kanagawa/widgets/pack.json"
    ),
    ("themes/nord/theme.json", "themes/nord/theme.json"),
    (
        "themes/nord/widgets/pack.json",
        "themes/nord/widgets/pack.json"
    ),
    ("themes/one-dark/theme.json", "themes/one-dark/theme.json"),
    (
        "themes/one-dark/widgets/pack.json",
        "themes/one-dark/widgets/pack.json"
    ),
    ("themes/prism/theme.json", "themes/prism/theme.json"),
    (
        "themes/prism/widgets/pack.json",
        "themes/prism/widgets/pack.json"
    ),
    ("themes/prism/LICENSE", "themes/prism/LICENSE"),
    ("themes/prism/README.md", "themes/prism/README.md"),
    ("themes/rose-pine/theme.json", "themes/rose-pine/theme.json"),
    (
        "themes/rose-pine/widgets/pack.json",
        "themes/rose-pine/widgets/pack.json"
    ),
    ("themes/solarized/theme.json", "themes/solarized/theme.json"),
    (
        "themes/solarized/widgets/pack.json",
        "themes/solarized/widgets/pack.json"
    ),
    (
        "themes/tokyo-night/theme.json",
        "themes/tokyo-night/theme.json"
    ),
    (
        "themes/tokyo-night/widgets/pack.json",
        "themes/tokyo-night/widgets/pack.json"
    ),
];

/// All embedded asset paths (fonts, flags, theme files, licenses).
pub fn all_paths() -> Vec<&'static str> {
    EMBEDDED_ASSETS.iter().map(|(path, _)| *path).collect()
}

/// Embedded bytes for `path` (`\` normalized to `/`), or `None` when unknown.
/// Pure counterpart of the GPUI `AssetSource::load` below.
pub fn embedded_asset_bytes(path: &str) -> Option<&'static [u8]> {
    let key = path.replace('\\', "/");
    EMBEDDED_ASSETS
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, bytes)| *bytes)
}

/// Embedded asset paths under `prefix`, mirroring `AssetSource::list` semantics
/// without the GPUI dependency.
pub fn embedded_asset_paths(prefix: &str) -> Vec<&'static str> {
    let prefix = prefix.replace('\\', "/");
    let prefix = prefix.trim_end_matches('/');
    all_paths()
        .into_iter()
        .filter(|candidate| {
            prefix.is_empty()
                || candidate.starts_with(&format!("{prefix}/"))
                || candidate
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .collect()
}

/// Embedded asset source. Pass to
/// `gpui::Application::with_platform(...).with_assets(EmbeddedAssets)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmbeddedAssets;

#[cfg(feature = "gpui")]
impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let key = path.replace('\\', "/");
        let bytes: Option<&'static [u8]> = EMBEDDED_ASSETS
            .iter()
            .find(|(candidate, _)| *candidate == key)
            .map(|(_, bytes)| *bytes);
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = path.replace('\\', "/");
        let prefix = prefix.trim_end_matches('/');
        let entries: Vec<SharedString> = all_paths()
            .into_iter()
            .filter(|candidate| {
                prefix.is_empty()
                    || candidate.starts_with(&format!("{prefix}/"))
                    || candidate
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .map(SharedString::from)
            .collect();
        Ok(entries)
    }
}

#[cfg(test)]
mod asset_tests;
