//! Native Windows 11 Acrylic + Direct2D/DirectWrite popup context menu with cascading hover submenus.
//!
//! Uses `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW` (Windows 11 Acrylic glass)
//! with hardware-accelerated Direct2D rounded hover pills, DirectWrite grayscale anti-aliasing,
//! `Segoe UI Variable Text`, and `Segoe Fluent Icons`.
#![allow(
    clippy::borrow_as_ptr,
    clippy::ref_as_ptr,
    clippy::undocumented_unsafe_blocks
)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::ref_option,
    clippy::struct_excessive_bools
)]

use opentaskbar_design::d2d::d2d_color_channels as rgba_f;
use opentaskbar_design::tokens::TypeRole;
use opentaskbar_platform::win32_helpers::{pt_in_rect, set_dwm_u32, set_window_long_ptr};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::HSTRING;
use windows_numerics::Vector2;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetMenu, GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSystemMenu,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IsChild, KillTimer, LoadCursorW,
    MF_BYPOSITION, PostMessageW, SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, WM_ACTIVATE, WM_CLOSE,
    WM_COMMAND, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

thread_local! {
    static ACTIVE_MENU_HWND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
}

/// Ends the current modal context menu on the dock's UI thread.
pub fn dismiss_active_menu() {
    let hwnd = ACTIVE_MENU_HWND.replace(std::ptr::null_mut());
    if !hwnd.is_null() {
        // SAFETY: the modal menu owns this HWND until its loop unwinds.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

use opentaskbar_core::settings::{DockSettings, SurfaceBackground, clear_crystal_tint_alpha};

use super::{ModalStep, modal_loop, register_popup_class};
use crate::host::{StepMode, step_index};
use crate::win32;
use opentaskbar_core::placement::{
    PlacementRequest, PopupAlignment, PopupSide, ScreenRect, place_popup,
};
use opentaskbar_design::fonts;
use opentaskbar_design::icons::{self, AppIcon};
use opentaskbar_design::spatial_glass::{
    DCompForeground, FrostedBody, FrostedSurface, SpatialGlassConfig, SpatialGlassHost,
    configure_host_backdrop_window,
};
use opentaskbar_design::{self, Rgb};

const WM_MOUSELEAVE: u32 = 0x02A3;
/// Re-checks a menu retained because a screen-capture overlay owns the
/// foreground. The overlay never sends the menu a second focus message when it
/// closes, so without this recheck the modal menu would stay open after the
/// screenshot and make the dock look frozen.
const TIMER_CAPTURE_RECHECK: usize = 0x4D43;
const CAPTURE_RECHECK_MS: u32 = 250;
/// Posted by background icon loaders to wake the open popup menu when new
/// Jump List bitmaps are ready on `MenuSession::icon_rx`.
pub const WM_MENU_ICONS_READY: u32 = 0x8001;
const DWMWCP_ROUND: u32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMSBT_TRANSIENTWINDOW: u32 = 3; // Windows 11 Acrylic backdrop
const MENU_W_DIPS: f32 = 268.0;
const MENU_MAX_W_DIPS: f32 = 360.0;
const MENU_WIDTH_HEADROOM_DIPS: f32 = 8.0;
const SUBMENU_W_DIPS: f32 = 232.0;
const MENU_LABEL_SHORTCUT_GAP_DIPS: f32 = 24.0;
const DOCK_POPUP_GAP_DIPS: f32 = 8.0;
const ROW_H_DIPS: f32 = 32.0;
const SEP_H_DIPS: f32 = 9.0;
const PAD_X_DIPS: f32 = 5.0;
const PAD_Y_DIPS: f32 = 5.0;
/// Maximum popup-menu viewport height in DIPs. Taller menus keep their full
/// content but scroll inside a window that always fits on the monitor.
const MENU_MAX_H_DIPS: f32 = 780.0;
/// Time the pointer is allowed to travel from a parent row into the submenu
/// before the submenu is considered abandoned.
const SUBMENU_HOVER_GRACE_MS: u64 = 200;

/// Asynchronous icon update delivered to an open popup menu: `(entry_id, bitmap)`.
pub type MenuIconUpdate = (u32, MenuBitmap);

/// Callback invoked once the popup menu HWND exists, receiving `(root_hwnd, dpi, tx, cancel)`
/// so callers can resolve icons off the UI thread and post [`WM_MENU_ICONS_READY`].
pub type MenuIconLoader = Box<
    dyn FnOnce(usize, f32, std::sync::mpsc::Sender<MenuIconUpdate>, std::sync::Arc<AtomicBool>)
        + Send,
>;

/// Applies incoming icon updates to matching `MenuEntry::Item` rows (top-level
/// and inside nested submenus). Returns `true` if any visible entry changed.
pub(crate) fn apply_menu_icon_updates(
    entries: &mut [MenuEntry],
    updates: &[MenuIconUpdate],
) -> bool {
    if updates.is_empty() {
        return false;
    }
    let mut changed = false;
    for entry in entries {
        match entry {
            MenuEntry::Item { id, image, .. } => {
                if let Some((_, bitmap)) = updates.iter().rev().find(|(uid, _)| *uid == *id)
                    && bitmap.is_usable()
                {
                    *image = Some(bitmap.clone());
                    changed = true;
                }
            }
            MenuEntry::Submenu { items, .. } => {
                if apply_menu_icon_updates(items, updates) {
                    changed = true;
                }
            }
            MenuEntry::Separator => {}
        }
    }
    changed
}

/// Optional icon image for a menu row, supplied by the caller when the row
/// should show an app's own button image instead of a Fluent glyph. Pixels are
/// top-down straight (unpremultiplied) BGRA32, as produced by the icon cache.
#[derive(Clone, Debug)]
pub struct MenuBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: std::sync::Arc<[u8]>,
}

impl MenuBitmap {
    #[must_use]
    pub fn new(width: u32, height: u32, bgra: impl Into<std::sync::Arc<[u8]>>) -> Self {
        Self {
            width,
            height,
            bgra: bgra.into(),
        }
    }

    #[must_use]
    pub fn is_usable(&self) -> bool {
        self.width > 0
            && self.height > 0
            && (self.width as usize)
                .checked_mul(self.height as usize)
                .is_some_and(|px| px.checked_mul(4).is_some_and(|len| self.bgra.len() >= len))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuIcon {
    /// No glyph at all: the icon column is left blank and the label keeps its
    /// usual alignment. Used for app-provided entries with no own image.
    None,
    Search,
    Settings,
    Activity,
    Folder,
    Terminal,
    Shield,
    Play,
    Monitor,
    Refresh,
    Power,
    Plus,
    Pin,
    Close,
    Trash,
    ChevronLeft,
    ChevronRight,
    Layers,
    Bell,
    Focus,
}

#[derive(Clone, Debug)]
pub enum MenuEntry {
    Item {
        id: u32,
        icon: MenuIcon,
        /// Optional app-supplied image drawn in the icon column in place of a glyph.
        image: Option<MenuBitmap>,
        label: Cow<'static, str>,
        shortcut: Option<Cow<'static, str>>,
        destructive: bool,
    },
    Submenu {
        icon: MenuIcon,
        label: Cow<'static, str>,
        items: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(id: u32, icon: MenuIcon, label: impl Into<Cow<'static, str>>) -> Self {
        Self::item_with_image(id, icon, None, label)
    }

    /// Item with an app-supplied icon image. The image takes precedence over
    /// `icon`; when absent, `MenuIcon::None` leaves the column blank.
    pub fn item_with_image(
        id: u32,
        icon: MenuIcon,
        image: Option<MenuBitmap>,
        label: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::Item {
            id,
            icon,
            image,
            label: label.into(),
            shortcut: None,
            destructive: false,
        }
    }

    pub fn with_shortcut(
        id: u32,
        icon: MenuIcon,
        label: impl Into<Cow<'static, str>>,
        shortcut: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::Item {
            id,
            icon,
            image: None,
            label: label.into(),
            shortcut: Some(shortcut.into()),
            destructive: false,
        }
    }

    pub fn destructive(id: u32, icon: MenuIcon, label: impl Into<Cow<'static, str>>) -> Self {
        Self::Item {
            id,
            icon,
            image: None,
            label: label.into(),
            shortcut: None,
            destructive: true,
        }
    }

    pub fn submenu(
        icon: MenuIcon,
        label: impl Into<Cow<'static, str>>,
        items: Vec<MenuEntry>,
    ) -> Self {
        Self::Submenu {
            icon,
            label: label.into(),
            items,
        }
    }
}

/// Stroke style for popup surfaces (menus and flyouts).
///
/// `width_dips <= 0.0` disables the stroke entirely. Values are clamped to the
/// settings UI range (`0..8`) and invalid (NaN/infinite) widths fall back to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderStyle {
    pub rgb: Rgb,
    pub width_dips: f32,
    /// True only when the owning surface (`menu_background` / `widget_background`) is in Glass mode.
    pub glass_mode: bool,
    /// Clear Crystal translucent tint alpha derived from the surface opacity.
    pub glass_tint_alpha: f32,
    /// Full optical Clear Crystal configuration used by `SpatialGlassHost` in Glass mode.
    pub glass_config: SpatialGlassConfig,
    /// Text/background pair of a menu that follows a clear dock in high contrast.
    pub system_colors: Option<(Rgb, Rgb)>,
}

impl BorderStyle {
    /// Popup menus follow the `menu_border_*` and `menu_background` settings.
    pub fn from_menu_settings(is_dark: bool, settings: &DockSettings) -> Self {
        let mut style = Self::from_settings(
            is_dark,
            &settings.menu_border_color,
            settings.menu_border_thickness,
            opentaskbar_design::theme::SurfaceRole::Menu,
        );
        style.glass_mode = settings.menu_background == SurfaceBackground::Glass;
        style.glass_tint_alpha = clear_crystal_tint_alpha(settings.menu_opacity, is_dark);
        // Active theme packs tint the glass body and rim; stock themes stay neutral.
        let (tint, rim) =
            opentaskbar_design::theme::theme_surface_tint("MenuMaterial", "MenuStroke");
        style.glass_config = SpatialGlassConfig::from_settings(
            settings,
            settings.menu_background,
            settings.menu_opacity,
            is_dark,
            false,
        )
        .with_theme_tint(tint, rim);
        if !settings.uses_clear_glass() {
            return style;
        }
        style.system_colors = crate::win32::forced_window_colors();
        if style.system_colors.is_some() {
            // High contrast: opaque system colours, nothing behind the text.
            style.glass_mode = false;
            style.glass_config.enabled = false;
        } else if !opentaskbar_design::theme::has_active_theme_customization() {
            style.glass_config = style.glass_config.with_frosted_body(
                FrostedSurface::Menu,
                settings.menu_opacity,
                opentaskbar_design::windows_palette::live_backdrop_available(),
            );
        }
        style
    }

    /// Widget flyouts follow the `widget_border_*` and `widget_background` settings.
    pub fn from_widget_settings(is_dark: bool, settings: &DockSettings) -> Self {
        let mut style = Self::from_settings(
            is_dark,
            &settings.widget_border_color,
            settings.widget_border_thickness,
            opentaskbar_design::theme::SurfaceRole::Widget,
        );
        style.glass_mode = settings.widget_background == SurfaceBackground::Glass;
        style.glass_tint_alpha = clear_crystal_tint_alpha(settings.widget_opacity, is_dark);
        style.glass_config = SpatialGlassConfig::from_settings(
            settings,
            settings.widget_background,
            settings.widget_opacity,
            is_dark,
            false,
        );
        style
    }

    fn from_settings(
        is_dark: bool,
        color: &Option<String>,
        thickness: f64,
        role: opentaskbar_design::theme::SurfaceRole,
    ) -> Self {
        let rgb = color
            .as_deref()
            .and_then(opentaskbar_design::parse_hex_rgb)
            .unwrap_or_else(|| role_border_rgb(is_dark, role));
        let width_dips = if thickness.is_finite() {
            thickness.clamp(0.0, 8.0) as f32
        } else {
            1.0
        };
        Self {
            rgb,
            width_dips,
            glass_mode: true,
            glass_tint_alpha: clear_crystal_tint_alpha(0.9, is_dark),
            glass_config: SpatialGlassConfig::default_glass(is_dark, 0.9),
            system_colors: None,
        }
    }
}

/// Border colour for a surface role: the role's own ladder (for a menu,
/// `MenuStroke` then `StrokeSubtle`) before the stock palette. Keeps
/// `DockBorderMaterial` from repainting menu or widget chrome, and skips
/// transparent candidates so a transparent winner cannot block the ladder.
fn role_border_rgb(is_dark: bool, role: opentaskbar_design::theme::SurfaceRole) -> Rgb {
    opentaskbar_design::theme::ThemeManager::resolve_alias_visible(role.border_keys())
        .and_then(|value| opentaskbar_design::theme::token_rgba(&value))
        .filter(|color| color.a > 0)
        .map(|color| (color.r, color.g, color.b))
        .unwrap_or_else(|| opentaskbar_design::palette(is_dark).border_rgb)
}

/// Screen edge a dock or bar is anchored to, used to place popup menus cleanly
/// outside the visible pill without guessing from raw HWND dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEdge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Explicit physical screen-pixel anchor for popup menus opened from a dock or top bar.
#[derive(Clone, Copy, Debug)]
pub struct MenuAnchor {
    /// Visible dock/bar pill rect in physical screen pixels (excluding transparent headroom).
    pub visible_rect: windows::Win32::Foundation::RECT,
    /// Known dock edge, or `None` for cursor-anchored popups (e.g., flyouts/trays).
    pub edge: Option<MenuEdge>,
}

/// Explicit origin for the next popup menu on this UI thread. Set by dock
/// right-click handling so the menu opens at the clicked icon instead of at
/// whatever position the cursor drifted to while the modal loop ran.
#[derive(Clone, Copy)]
pub struct MenuOrigin {
    point: POINT,
    anchor: Option<MenuAnchor>,
}

thread_local! {
    static EXPLICIT_MENU_ORIGIN: std::cell::RefCell<Option<MenuOrigin>> =
        const { std::cell::RefCell::new(None) };
}

pub struct MenuTextFormats {
    dwrite: IDWriteFactory,
    text_fmt: IDWriteTextFormat,
    hint_fmt: IDWriteTextFormat,
    icon_fmt: IDWriteTextFormat,
    chevron_fmt: IDWriteTextFormat,
}

pub struct MenuD2d {
    rt: ID2D1HwndRenderTarget,
    formats: MenuTextFormats,
}

pub struct MenuPane {
    hwnd: HWND,
    dpi: f32,
    is_dark: bool,
    acrylic: bool,
    screen_rect: RECT,
    entries: Vec<MenuEntry>,
    /// Number of entries in the scrollable top section (the remainder, if any,
    /// belong to the fixed non-scrolling bottom section).
    top_count: usize,
    /// Full, unscrolled content height of the top section in physical pixels.
    top_content_h: i32,
    /// Visible viewport height of the top section in physical pixels.
    top_viewport_h: i32,
    /// Pane-local Y coordinate of the fixed divider between top and bottom sections.
    divider_y: Option<i32>,
    /// Pane-local Y coordinate where the fixed footer starts, when present.
    footer_start: Option<i32>,
    /// Total viewport height of the pane window in physical pixels.
    viewport_h: i32,
    /// Scroll offset in physical pixels into `top_content_h`.
    scroll_y: i32,
    row_rects: Vec<Option<RECT>>,
    hovered: Option<usize>,
    /// Keyboard cursor over selectable rows; independent of hover so mouse and
    /// keyboard highlighting can coexist without fighting each other.
    keyboard_index: Option<usize>,
    open_submenu_idx: Option<usize>,
    tracking: bool,
    d2d: Option<MenuD2d>,
    /// Clear Crystal optical glass host (`topmost = false`) + DComp foreground (`topmost = true`),
    /// active strictly when `border.glass_config.enabled` is true.
    spatial_glass: Option<SpatialGlassHost>,
    dcomp_fg: Option<DCompForeground>,
    glass_formats: Option<MenuTextFormats>,
    /// Nesting depth: `0` for the root popup menu, `1+` for cascading submenus.
    depth: usize,
    border: BorderStyle,
    session: *mut MenuSession,
    /// MSAA/UIA child buttons mirroring the visible rows.
    accessible: accessible::AccessibleRows,
}

impl MenuPane {
    fn is_submenu(&self) -> bool {
        self.depth > 0
    }

    /// Mirrors the visible rows into the accessible child windows, using the
    /// same layout snapshot the paint path draws from.
    fn sync_accessible(&mut self) {
        let Self {
            hwnd,
            dpi,
            entries,
            top_count,
            top_viewport_h,
            footer_start,
            viewport_h,
            scroll_y,
            row_rects,
            screen_rect,
            accessible,
            ..
        } = self;
        accessible.sync(
            *hwnd,
            entries,
            row_rects,
            accessible::RowGeometry {
                top_count: *top_count,
                scroll_y: *scroll_y,
                top_viewport_h: *top_viewport_h,
                viewport_h: *viewport_h,
                footer_start: *footer_start,
                dpi: *dpi,
                menu_w: screen_rect.right - screen_rect.left,
            },
        );
    }

    /// Pane-local visible rect of row `index`, or `None` when it is scrolled or
    /// clipped out of the viewport.
    fn visible_row_local_rect(&self, index: usize) -> Option<RECT> {
        let row = self.row_rects.get(index).copied().flatten()?;
        let is_footer = index >= self.top_count;
        let rc = visible_row_local_rect(row, is_footer, self.scroll_y, self.top_viewport_h)?;
        let top = rc.top.max(if is_footer { self.top_viewport_h } else { 0 });
        let bottom = rc.bottom.min(self.viewport_h);
        (bottom > top).then_some(RECT { top, bottom, ..rc })
    }

    /// Announces the keyboard cursor on row `index` to assistive technology.
    fn announce_row_focus(&self, index: usize) {
        if let Some(key) = accessible::row_key(&self.entries, index) {
            self.accessible.announce_focus(key);
        }
    }

    /// Announces the pointer selection on row `index` to assistive technology.
    fn announce_row_selection(&self, index: usize) {
        if let Some(key) = accessible::row_key(&self.entries, index) {
            self.accessible.announce_selection(key);
        }
    }
}

pub struct OpenSubmenu {
    pane: Box<MenuPane>,
    /// Monotonic open time, used for the parent-to-submenu travel grace window.
    opened_at: Instant,
    /// Row index in the parent pane that owns this submenu.
    parent_idx: usize,
    /// Cached parent pane rect (screen coords).
    parent_pane_rect: RECT,
    /// Cached visible anchor row rect (screen coords).
    parent_row_rect: RECT,
    /// Horizontal side on which this submenu opened relative to its parent.
    side: PopupSide,
}

pub struct MenuSession {
    hinstance: windows_sys::Win32::Foundation::HINSTANCE,
    class_name: Vec<u16>,
    dpi: f32,
    is_dark: bool,
    border: BorderStyle,
    root: *mut MenuPane,
    /// Cascading stack of open submenus: `submenus[0]` is a child of `root`,
    /// `submenus[k]` is a child of `submenus[k - 1]`.
    submenus: Vec<OpenSubmenu>,
    selected_id: Option<u32>,
    done: AtomicBool,
    icon_rx: Option<std::sync::mpsc::Receiver<MenuIconUpdate>>,
}

use opentaskbar_core::wide;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKeyAction {
    Escape,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
    Confirm,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCloseAction {
    None,
    EndSession,
}

#[cfg(test)]
fn compute_menu_width_dips(entries: &[MenuEntry], min_w: f32, max_w: f32) -> f32 {
    let formats = create_menu_formats();
    compute_menu_width_dips_with_formats(entries, min_w, max_w, formats.as_ref())
}

/// Snapshot of immutable session data needed to create a pane.
///
/// Passed by value so `open_submenu` never has to borrow the `MenuSession` it
/// already holds mutably while Win32 synchronously dispatches messages.
#[derive(Clone, Copy)]
pub struct SessionInfo {
    /// Raw pointer only: never dereferenced by `create_pane_window`, so no borrow
    /// of the (possibly mutably borrowed) `MenuSession` is created there.
    session: *mut MenuSession,
    hinstance: windows_sys::Win32::Foundation::HINSTANCE,
    class_name: *const u16,
    dpi: f32,
    is_dark: bool,
    border: BorderStyle,
}

impl MenuSession {
    fn info(&mut self) -> SessionInfo {
        SessionInfo {
            session: self as *mut MenuSession,
            hinstance: self.hinstance,
            class_name: self.class_name.as_ptr(),
            dpi: self.dpi,
            is_dark: self.is_dark,
            border: self.border,
        }
    }
}

impl MenuSession {
    fn pane_ptr_at_depth(&mut self, depth: usize) -> *mut MenuPane {
        if depth == 0 {
            self.root
        } else {
            self.submenus
                .get_mut(depth - 1)
                .map_or(std::ptr::null_mut(), |sub| &mut *sub.pane as *mut MenuPane)
        }
    }

    fn is_own_pane(&self, hwnd: HWND) -> bool {
        let owns = |pane_hwnd: HWND| {
            pane_hwnd == hwnd
                || (!pane_hwnd.is_null()
                    && !hwnd.is_null()
                    // Accessibility proxies are child windows of a pane; focus
                    // moving to one must not close the menu.
                    && unsafe { IsChild(pane_hwnd, hwnd) } != 0)
        };
        if !self.root.is_null() && owns(unsafe { (*self.root).hwnd }) {
            return true;
        }
        self.submenus.iter().any(|sub| owns(sub.pane.hwnd))
    }

    /// Closes open submenus from `from_level` (0 = child of root) onward,
    /// clearing `open_submenu_idx` on the parent pane at depth `from_level`.
    fn close_submenus_from(&mut self, from_level: usize) {
        while self.submenus.len() > from_level {
            if let Some(mut sub) = self.submenus.pop() {
                destroy_pane(&mut sub.pane);
            }
        }
        let parent_ptr = self.pane_ptr_at_depth(from_level);
        if !parent_ptr.is_null() {
            let parent = unsafe { &mut *parent_ptr };
            if parent.open_submenu_idx.take().is_some() {
                unsafe {
                    InvalidateRect(parent.hwnd, std::ptr::null(), 0);
                }
            }
        }
    }

    /// Opens (or keeps) a cascading submenu attached to row `parent_idx` of the
    /// pane at `parent_depth` (0 = root, 1+ = nested submenu).
    fn open_submenu_from(
        &mut self,
        parent_depth: usize,
        parent_idx: usize,
        items: Vec<MenuEntry>,
        focus_first: bool,
    ) {
        if self.root.is_null() || items.is_empty() || parent_depth >= NATIVE_MENU_MAX_DEPTH {
            return;
        }
        let parent_ptr = self.pane_ptr_at_depth(parent_depth);
        if parent_ptr.is_null() {
            return;
        }
        // Snapshot immutable session info and parent geometry before creating
        // any HWND (`create_pane_window` can synchronously dispatch messages).
        let info = self.info();
        let (already_open, parent_screen_rect, anchor_row_screen) = unsafe {
            let parent = &*parent_ptr;
            let already = parent.open_submenu_idx == Some(parent_idx)
                && self.submenus.len() > parent_depth
                && self.submenus[parent_depth].parent_idx == parent_idx;
            (
                already,
                parent.screen_rect,
                visible_row_screen_rect(parent, parent_idx),
            )
        };
        if already_open {
            if focus_first && let Some(child) = self.submenus.get_mut(parent_depth) {
                child.pane.keyboard_index =
                    selectable_indices(&child.pane.entries).first().copied();
                unsafe {
                    InvalidateRect(child.pane.hwnd, std::ptr::null(), 0);
                }
                if let Some(idx) = child.pane.keyboard_index {
                    child.pane.announce_row_focus(idx);
                }
            }
            return;
        }
        let Some(anchor_row_screen) = anchor_row_screen else {
            return;
        };

        // Close any existing submenu at this depth or deeper.
        self.close_submenus_from(parent_depth);

        let sub_formats = create_menu_formats();
        let sub_width_dips = compute_menu_width_dips_with_formats(
            &items,
            SUBMENU_W_DIPS,
            menu_max_width_dips(),
            sub_formats.as_ref(),
        );
        let dpi = self.dpi.max(0.5);
        let probe_x =
            anchor_row_screen.left + (anchor_row_screen.right - anchor_row_screen.left) / 2;
        let probe_y =
            anchor_row_screen.top + (anchor_row_screen.bottom - anchor_row_screen.top) / 2;
        let (work_area, _) = crate::flyout::monitor_work_area_at(probe_x, probe_y);
        let margin = (8.0 * dpi).round() as i32;
        let layout = compute_menu_layout(
            &items,
            &[],
            sub_width_dips,
            work_area.bottom.saturating_sub(work_area.top),
            margin,
            dpi,
        );
        let default_side = crate::direction::pick(
            crate::direction::direction(),
            PopupSide::Right,
            PopupSide::Left,
        );
        let preferred_side = if parent_depth == 0 {
            default_side
        } else {
            self.submenus
                .get(parent_depth - 1)
                .map_or(default_side, |parent_sub| parent_sub.side)
        };
        let placement = compute_submenu_placement(
            ScreenRect {
                left: parent_screen_rect.left,
                top: parent_screen_rect.top,
                right: parent_screen_rect.right,
                bottom: parent_screen_rect.bottom,
            },
            ScreenRect {
                left: anchor_row_screen.left,
                top: anchor_row_screen.top,
                right: anchor_row_screen.right,
                bottom: anchor_row_screen.bottom,
            },
            layout.menu_w,
            layout.viewport_h,
            ScreenRect {
                left: work_area.left,
                top: work_area.top,
                right: work_area.right,
                bottom: work_area.bottom,
            },
            dpi,
            preferred_side,
        );

        let initial_keyboard = if focus_first {
            selectable_indices(&items).first().copied()
        } else {
            None
        };
        if let Some(mut sub_pane) = create_pane_window(
            info,
            items,
            layout,
            placement.rect.left,
            placement.rect.top,
            parent_depth + 1,
            sub_formats,
        ) {
            if initial_keyboard.is_some() {
                sub_pane.keyboard_index = initial_keyboard;
                unsafe {
                    InvalidateRect(sub_pane.hwnd, std::ptr::null(), 0);
                }
            }
            self.submenus.push(OpenSubmenu {
                pane: sub_pane,
                opened_at: Instant::now(),
                parent_idx,
                parent_pane_rect: parent_screen_rect,
                parent_row_rect: anchor_row_screen,
                side: placement.side,
            });
            // Keyboard/accessibility opening moves the cursor into the new
            // submenu; follow it with a focus announcement.
            if focus_first
                && let Some(sub) = self.submenus.last()
                && let Some(idx) = sub.pane.keyboard_index
            {
                sub.pane.announce_row_focus(idx);
            }
            let parent_ptr = self.pane_ptr_at_depth(parent_depth);
            if !parent_ptr.is_null() {
                let parent = unsafe { &mut *parent_ptr };
                parent.open_submenu_idx = Some(parent_idx);
                unsafe {
                    InvalidateRect(parent.hwnd, std::ptr::null(), 0);
                }
            }
        }
    }

    /// Updates open submenu anchor positions when the pane at `scrolled_depth`
    /// scrolls. Closes the child submenu (and any deeper descendants) as soon
    /// as its anchored row leaves the parent's visible scrollable viewport.
    fn sync_submenus_after_scroll(&mut self, scrolled_depth: usize) {
        let mut level = scrolled_depth;
        while level < self.submenus.len() {
            let parent_ptr = self.pane_ptr_at_depth(level);
            if parent_ptr.is_null() {
                self.close_submenus_from(level);
                return;
            }
            let parent_idx = self.submenus[level].parent_idx;
            let (parent_screen_rect, anchor_row_screen) = unsafe {
                let parent = &*parent_ptr;
                (
                    parent.screen_rect,
                    visible_row_screen_rect(parent, parent_idx),
                )
            };
            let Some(anchor_row_screen) = anchor_row_screen else {
                self.close_submenus_from(level);
                return;
            };
            let sub_w = self.submenus[level].pane.screen_rect.right
                - self.submenus[level].pane.screen_rect.left;
            let sub_h = self.submenus[level].pane.screen_rect.bottom
                - self.submenus[level].pane.screen_rect.top;
            let probe_x =
                anchor_row_screen.left + (anchor_row_screen.right - anchor_row_screen.left) / 2;
            let probe_y =
                anchor_row_screen.top + (anchor_row_screen.bottom - anchor_row_screen.top) / 2;
            let (work_area, _) = crate::flyout::monitor_work_area_at(probe_x, probe_y);
            let preferred_side = if level == 0 {
                PopupSide::Right
            } else {
                self.submenus[level - 1].side
            };
            let placement = compute_submenu_placement(
                ScreenRect {
                    left: parent_screen_rect.left,
                    top: parent_screen_rect.top,
                    right: parent_screen_rect.right,
                    bottom: parent_screen_rect.bottom,
                },
                ScreenRect {
                    left: anchor_row_screen.left,
                    top: anchor_row_screen.top,
                    right: anchor_row_screen.right,
                    bottom: anchor_row_screen.bottom,
                },
                sub_w,
                sub_h,
                ScreenRect {
                    left: work_area.left,
                    top: work_area.top,
                    right: work_area.right,
                    bottom: work_area.bottom,
                },
                self.dpi,
                preferred_side,
            );
            let sub = &mut self.submenus[level];
            let new_rect = RECT {
                left: placement.rect.left,
                top: placement.rect.top,
                right: placement.rect.left + sub_w,
                bottom: placement.rect.top + sub_h,
            };
            if new_rect.left != sub.pane.screen_rect.left
                || new_rect.top != sub.pane.screen_rect.top
            {
                sub.pane.screen_rect = new_rect;
                unsafe {
                    SetWindowPos(
                        sub.pane.hwnd,
                        HWND_TOPMOST,
                        new_rect.left,
                        new_rect.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            sub.parent_pane_rect = parent_screen_rect;
            sub.parent_row_rect = anchor_row_screen;
            sub.side = placement.side;
            level += 1;
        }
    }

    /// Re-evaluates open submenus from deepest to shallowest against the
    /// current screen pointer position.
    fn refresh_submenu_hover(&mut self, pointer_screen: Option<(i32, i32)>) {
        while let Some(level) = self.submenus.len().checked_sub(1) {
            let sub = &self.submenus[level];
            let elapsed_ms = Some(sub.opened_at.elapsed().as_millis().min(u64::MAX as u128) as u64);
            let close = should_close_submenu(
                true,
                elapsed_ms,
                pointer_screen,
                Some(sub.parent_pane_rect),
                Some(sub.parent_row_rect),
                Some(sub.pane.screen_rect),
                SUBMENU_HOVER_GRACE_MS,
            );
            if close {
                self.close_submenus_from(level);
            } else {
                break;
            }
        }
    }

    fn wheel_target_pane(&mut self, point: (i32, i32)) -> Option<(*mut MenuPane, usize)> {
        for level in (0..self.submenus.len()).rev() {
            if pt_in_rect(&self.submenus[level].pane.screen_rect, point.0, point.1) {
                return Some((&mut *self.submenus[level].pane as *mut MenuPane, level + 1));
            }
        }
        if !self.root.is_null() {
            let root_rect = unsafe { (*self.root).screen_rect };
            if pt_in_rect(&root_rect, point.0, point.1) {
                return Some((self.root, 0));
            }
        }
        None
    }

    fn active_keyboard_pane(&mut self) -> Option<(*mut MenuPane, usize)> {
        if let Some(level) = self.submenus.len().checked_sub(1) {
            Some((&mut *self.submenus[level].pane as *mut MenuPane, level + 1))
        } else if !self.root.is_null() {
            Some((self.root, 0))
        } else {
            None
        }
    }
}

/// Computes the screen-space rect of a pane's row, shifted by `scroll_y` for
/// scrollable top rows and returning `None` if a top row has scrolled out of
/// the visible scrollable viewport.
fn visible_row_screen_rect(pane: &MenuPane, idx: usize) -> Option<RECT> {
    let row = pane.row_rects.get(idx).copied().flatten()?;
    let is_footer = idx >= pane.top_count;
    let visible = visible_row_local_rect(row, is_footer, pane.scroll_y, pane.top_viewport_h)?;
    Some(screen_row_rect(&pane.screen_rect, &visible))
}

impl MenuPane {
    fn live_client_size_px(&self) -> (u32, u32) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        if !self.hwnd.is_null() && unsafe { GetClientRect(self.hwnd, &mut rc) } != 0 {
            let w = (rc.right - rc.left).max(1) as u32;
            let h = (rc.bottom - rc.top).max(1) as u32;
            return (w, h);
        }
        let w = (self.screen_rect.right - self.screen_rect.left).max(1) as u32;
        let h = (self.screen_rect.bottom - self.screen_rect.top).max(1) as u32;
        (w, h)
    }

    fn paint_glass_surface(&mut self) {
        let Some(ref fmts) = self.glass_formats else {
            return;
        };
        let (w_px, h_px) = self.live_client_size_px();
        let dpi = self.dpi.max(0.5);
        let is_dark = self.is_dark;
        let actual_width_dips = (w_px as f32) / dpi;
        let actual_height_dips = (h_px as f32) / dpi;
        let border = self.border;
        let hovered = self.hovered;
        let keyboard_index = self.keyboard_index;
        let open_submenu_idx = self.open_submenu_idx;
        let scroll_y = self.scroll_y;
        let viewport_h = self.viewport_h;
        let top_count = self.top_count;
        let top_content_h = self.top_content_h;
        let top_viewport_h = self.top_viewport_h;
        let divider_y = self.divider_y;
        let entries = &self.entries;
        let row_rects = &self.row_rects;
        if let Some(ref mut fg) = self.dcomp_fg {
            let _ = fg.draw(w_px, h_px, dpi, |dc| {
                let rt: &ID2D1RenderTarget = dc;
                draw_menu_entries_rt(
                    rt,
                    fmts,
                    entries,
                    row_rects,
                    top_count,
                    top_content_h,
                    top_viewport_h,
                    divider_y,
                    is_dark,
                    true,
                    true,
                    dpi,
                    actual_width_dips,
                    actual_height_dips,
                    border,
                    hovered,
                    keyboard_index,
                    open_submenu_idx,
                    scroll_y,
                    viewport_h,
                )
            });
        }
    }

    fn paint(&mut self) {
        let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        let hdc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        if !hdc.is_null() {
            if self.dcomp_fg.is_some() {
                self.paint_glass_surface();
            } else if let Some(ref d2d) = self.d2d {
                let _ = self.paint_d2d(d2d);
            }
            unsafe {
                EndPaint(self.hwnd, &ps);
            }
        }
        // Mirrors the rows that were just painted; unchanged rows touch no
        // window, so this stays cheap on every frame.
        self.sync_accessible();
    }

    fn paint_d2d(&self, d2d: &MenuD2d) -> windows::core::Result<()> {
        let rt: &ID2D1RenderTarget = &d2d.rt;
        let (w_px, h_px) = self.live_client_size_px();
        let dpi = self.dpi.max(0.5);
        let actual_width_dips = (w_px as f32) / dpi;
        let actual_height_dips = (h_px as f32) / dpi;
        unsafe {
            rt.BeginDraw();
        }
        let res = draw_menu_entries_rt(
            rt,
            &d2d.formats,
            &self.entries,
            &self.row_rects,
            self.top_count,
            self.top_content_h,
            self.top_viewport_h,
            self.divider_y,
            self.is_dark,
            self.acrylic,
            false,
            dpi,
            actual_width_dips,
            actual_height_dips,
            self.border,
            self.hovered,
            self.keyboard_index,
            self.open_submenu_idx,
            self.scroll_y,
            self.viewport_h,
        );
        unsafe {
            let end_res = rt.EndDraw(None, None);
            res.and(end_res)
        }
    }
}

thread_local! {
    /// Menu `WndProc` frames currently active on this UI thread. Synchronous
    /// Win32 calls (`SetWindowPos`, `ShowWindow`, `DestroyWindow`) can dispatch
    /// messages back into the same window; a re-entrant call must not create a
    /// second `&mut` to the same `MenuPane` / `MenuSession`.
    static MENU_WNDPROC_ACTIVE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// HWND-based re-entrancy guard, mirroring the dock's `DockWndProcGuard`.
pub(crate) struct MenuWndProcGuard {
    hwnd: usize,
}

impl MenuWndProcGuard {
    fn try_enter(hwnd: usize) -> Option<Self> {
        MENU_WNDPROC_ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            if active.contains(&hwnd) {
                None
            } else {
                active.push(hwnd);
                Some(Self { hwnd })
            }
        })
    }
}

impl Drop for MenuWndProcGuard {
    fn drop(&mut self) {
        MENU_WNDPROC_ACTIVE.with(|active| {
            active.borrow_mut().retain(|&h| h != self.hwnd);
        });
    }
}

// Modularized facade: implementation lives in the sibling `mod` files below.
mod accessible;
mod input;
mod layout;
mod model;
mod paint;

pub use self::input::*;
pub use self::layout::*;
pub use self::model::*;
pub use self::paint::*;

#[cfg(test)]
mod tests;
