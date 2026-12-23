//! Vector icon catalog shared across Dock, Context Menus, Flyouts, and GPUI Settings.
//!
//! Three complementary sources, one API:
//! * the native `Segoe Fluent Icons` glyph catalog (Windows 11),
//! * a Win10-compatible `Segoe MDL2 Assets` fallback list,
//! * 92 Lucide `StreamGeometry` paths ported 1:1 from `Design/Icons/*.xaml`.

#[path = "lucide_paths.rs"]
mod lucide_paths;

// Shared PUA codepoints. Both font families and `MDL2_FALLBACKS` reference these
// constants so a glyph is written once, not duplicated across three tables.
const CHEVRON_UP: &str = "\u{E70D}";
const CHEVRON_DOWN: &str = "\u{E70E}";
const PLUS: &str = "\u{E710}";
const CLOSE: &str = "\u{E711}";
const CHECK: &str = "\u{E73E}";
const SAVE: &str = "\u{E8BB}";
// `U+E74D` is `Delete` (trash can) in both Segoe Fluent Icons and Segoe MDL2 Assets.
// Note: `U+E921..=U+E923` are ChromeMinimize/ChromeMaximize/ChromeRestore and must never
// be used for Recycle Bin or Delete icons.
const DELETE: &str = "\u{E74D}";
const BIN_EMPTY: &str = DELETE;
const BIN_FULL: &str = DELETE;

/// One `(Fluent, MDL2)` pair per icon, indexed by `AppIcon` discriminant.
const GLYPHS: [(&str, &str); 33] = [
    ("\u{E721}", "\u{E721}"),     // Search
    ("\u{E7C4}", "\u{E7C4}"),     // TaskView
    (CHEVRON_DOWN, CHEVRON_DOWN), // TrayChevron
    (BIN_EMPTY, BIN_EMPTY),       // RecycleBinEmpty
    (BIN_FULL, BIN_FULL),         // RecycleBinFull
    ("\u{E8B7}", "\u{E8B7}"),     // Folder
    ("\u{F0E2}", "\u{F0E2}"),     // LayoutGrid
    ("\u{E713}", "\u{E713}"),     // Settings
    ("\u{E9D9}", "\u{E9D9}"),     // Activity
    ("\u{E756}", "\u{E756}"),     // Terminal
    ("\u{EA18}", "\u{EA18}"),     // Shield
    ("\u{E768}", "\u{E768}"),     // Play
    ("\u{E7F4}", "\u{E7F4}"),     // Monitor
    ("\u{E72C}", "\u{E72C}"),     // RefreshCw
    ("\u{E7E8}", "\u{E7E8}"),     // Power
    (PLUS, PLUS),                 // Plus
    ("\u{E718}", "\u{E718}"),     // Pin
    (CLOSE, CLOSE),               // Close
    (DELETE, DELETE),             // Trash2
    ("\u{E76B}", "\u{E76B}"),     // ChevronLeft (prev page)
    ("\u{E76C}", "\u{E76C}"),     // ChevronRight (next page)
    ("\u{E81E}", "\u{E81E}"),     // Layers
    ("\u{EA8F}", "\u{EA8F}"),     // Bell
    ("\u{E708}", "\u{E708}"),     // Moon
    ("\u{E90E}", "\u{E90E}"),     // NavDock
    ("\u{F246}", "\u{F246}"),     // NavWidgets
    ("\u{E8A1}", "\u{E8A1}"),     // NavDynamicIsland
    ("\u{E790}", "\u{E790}"),     // NavThemes
    ("\u{E946}", "\u{E946}"),     // NavAbout
    ("\u{E8FE}", "\u{E8FE}"),     // Scan
    ("\u{ECA5}", "\u{ECA5}"),     // Group
    ("\u{E8CB}", "\u{E8CB}"),     // Sort
    (CHECK, CHECK),               // Check
];

/// Unified icon catalog backed by Windows 11's native `Segoe Fluent Icons` font.
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppIcon {
    // Dock shell
    Search,
    TaskView,
    TrayChevron,
    RecycleBinEmpty,
    RecycleBinFull,
    // Dock widget chips
    Folder,
    LayoutGrid,
    // Context menus & flyouts
    Settings,
    Activity,
    Terminal,
    Shield,
    Play,
    Monitor,
    RefreshCw,
    Power,
    Plus,
    Pin,
    Close,
    Trash2,
    ChevronLeft,
    ChevronRight,
    Layers,
    Bell,
    Moon,
    // Settings sidebar navigation
    NavDock,
    NavWidgets,
    NavDynamicIsland,
    NavThemes,
    NavAbout,
    // Screenshot / capture widget
    Scan,
    // Group Editor and selection controls
    Group,
    Sort,
    Check,
}

/// Official Windows 11 `Segoe Fluent Icons` Unicode codepoint for each icon.
pub const fn fluent_glyph(icon: AppIcon) -> &'static str {
    GLYPHS[icon as usize].0
}

/// A semantic MDL2 glyph by name (including chevrons/check/save without an `AppIcon`).
pub fn named_glyph(name: &str) -> Option<&'static str> {
    mdl2_named(name).or_else(|| match name.to_ascii_lowercase().as_str() {
        "chevronleft" | "chevronleftfluent" => Some(fluent_glyph(AppIcon::ChevronLeft)),
        "chevronright" | "chevronrightfluent" => Some(fluent_glyph(AppIcon::ChevronRight)),
        "clock" => Some("\u{E823}"),
        _ => None,
    })
}

/// Win10-compatible `Segoe MDL2 Assets` fallback set (semantic name → PUA glyph).
///
/// These nine codepoints are the ones the shell guarantees as far back as Windows 10.
/// Anything not covered here keeps its Fluent codepoint (MDL2 shares most of them).
pub const MDL2_FALLBACKS: &[(&str, &str); 9] = &[
    ("ChevronUp", CHEVRON_UP),
    ("ChevronDown", CHEVRON_DOWN),
    ("Plus", PLUS),
    ("Close", CLOSE),
    ("Check", CHECK),
    ("Save", SAVE),
    ("RecycleBinEmpty", BIN_EMPTY),
    ("RecycleBinFull", BIN_FULL),
    ("Delete", DELETE),
];

/// Resolves one of the nine guaranteed MDL2 glyphs by its semantic name.
pub fn mdl2_named(name: &str) -> Option<&'static str> {
    MDL2_FALLBACKS
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, glyph)| *glyph)
}

/// MDL2 equivalent for a dock/menu icon. Unmapped icons reuse the shared Fluent codepoint.
pub const fn mdl2_glyph(icon: AppIcon) -> &'static str {
    GLYPHS[icon as usize].1
}

/// `true` when Windows 11's `Segoe Fluent Icons` family is installed. On Windows 10
/// the renderer switches to the MDL2 fallback list with the same semantic glyphs.
///
/// The installed font set is fixed for the process lifetime, so the linear scan of
/// the system collection runs once instead of on every menu/chip format creation.
pub fn fluent_font_installed() -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| super::fonts::font_family_installed("Segoe Fluent Icons"))
}

/// Font family to use for shell glyphs on this machine.
pub fn icon_font_family() -> &'static str {
    if fluent_font_installed() {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    }
}

/// Glyph matching [`icon_font_family`] for `icon`.
pub fn glyph_for_icon(icon: AppIcon) -> &'static str {
    if fluent_font_installed() {
        fluent_glyph(icon)
    } else {
        mdl2_glyph(icon)
    }
}

/// Exact Lucide `StreamGeometry` path data for a reference icon resource key
/// (`IconWifi`, `IconPlayFill`, `IconNavDock`, …). Unknown names return `None`.
pub fn lucide(name: &str) -> Option<&'static str> {
    lucide_paths::LUCIDE_PATHS
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, path)| *path)
}

/// Every ported Lucide key (94 entries, including the two Lucide-style brand marks).
pub fn lucide_names() -> impl Iterator<Item = &'static str> {
    lucide_paths::LUCIDE_PATHS.iter().map(|(key, _)| *key)
}

#[cfg(test)]
mod tests;
